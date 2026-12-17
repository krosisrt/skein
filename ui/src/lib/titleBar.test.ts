import { describe, expect, it } from 'vitest';
import {
  LADDER,
  asTitleMode,
  commandText,
  counts,
  elapsed,
  need,
  pathForms,
  pickStep,
  readableOn,
  sshCommand,
  tildePath,
  whoOf,
  type Widths,
} from './titleBar';
import { DEFAULT_PROMPT } from './notices';

describe('title bar: words', () => {
  it('reads the setting, full by default', () => {
    expect(asTitleMode('window')).toBe('window');
    expect(asTitleMode(undefined)).toBe('full');
    expect(asTitleMode('everything')).toBe('full');
  });

  it('drops the prompt before the command', () => {
    expect(commandText('deploy@staging-api-1:~/releases$ npm run build')).toBe('npm run build');
    expect(commandText('[root@db ~]# systemctl status nginx')).toBe('systemctl status nginx');
    expect(commandText('❯ cargo test')).toBe('cargo test');
    expect(commandText('make deploy')).toBe('make deploy');
    expect(commandText('   ')).toBe('');
  });

  it('uses the host\'s own prompt pattern, anchored or not', () => {
    expect(commandText('db1 >>> vacuum full', />>> $/)).toBe('vacuum full');
    expect(commandText('pg@db1:~$ ls', DEFAULT_PROMPT)).toBe('ls');
    // An escaped dollar at the end is the prompt's own character, not the line's end.
    expect(commandText('cost\\$ du -sh', /cost\\\$/)).toBe('du -sh');
  });

  it('splits user and host out of a target', () => {
    expect(whoOf('prod-db-1', 'postgres')).toEqual({ user: 'postgres', host: 'prod-db-1' });
    expect(whoOf('deploy@10.0.0.5:2222')).toEqual({ user: 'deploy', host: '10.0.0.5' });
    expect(whoOf('root@[fe80::1]:22')).toEqual({ user: 'root', host: 'fe80::1' });
    expect(whoOf('gitea')).toEqual({ user: '', host: 'gitea' });
  });

  it('gives the ssh command back', () => {
    expect(sshCommand('prod-db-1')).toBe('ssh prod-db-1');
    expect(sshCommand('deploy@10.0.0.5:2222')).toBe('ssh -p 2222 deploy@10.0.0.5');
    expect(sshCommand('root@[fe80::1]:22')).toBe('ssh -p 22 root@fe80::1');
  });

  it('writes the home folder as ~', () => {
    expect(tildePath('/home/deploy/releases/x', 'deploy')).toBe('~/releases/x');
    expect(tildePath('/Users/ana', 'ana')).toBe('~');
    expect(tildePath('/root/.ssh', 'root')).toBe('~/.ssh');
    expect(tildePath('/home/deployer/x', 'deploy')).toBe('/home/deployer/x');
    expect(tildePath('/var/log', '')).toBe('/var/log');
  });

  it('shortens a folder from the middle, then to its name', () => {
    expect(pathForms('~/releases/2026-12-15')).toEqual(['~/releases/2026-12-15', '~/…/2026-12-15', '2026-12-15']);
    expect(pathForms('/var/lib/postgresql/16/main')).toEqual(['/var/lib/postgresql/16/main', '/var/…/main', 'main']);
    expect(pathForms('/etc/nginx')).toEqual(['/etc/nginx', '/etc/nginx', 'nginx']);
    expect(pathForms('~')).toEqual(['~', '~', '~']);
    expect(pathForms('/')).toEqual(['/', '/', '/']);
  });

  it('writes the warn label in black or white, whichever reads', () => {
    expect(readableOn('#c43c3c')).toBe('#ffffff');
    // A lighter red has more contrast with black (5.3:1) than with white (4:1).
    expect(readableOn('#d9534f')).toBe('#000000');
    expect(readableOn('#e0a84e')).toBe('#000000');
    expect(readableOn('#ff0')).toBe('#000000');
    expect(readableOn('#1c1c1e')).toBe('#ffffff');
    expect(readableOn(null)).toBe('#ffffff');
    expect(readableOn('red')).toBe('#ffffff');
  });

  it('keeps times short and steady', () => {
    expect(elapsed(12_400)).toBe('12s');
    expect(elapsed(192_000)).toBe('3m 12s');
    expect(elapsed(12 * 60_000 + 5_000)).toBe('12m');
    expect(elapsed(64 * 60_000)).toBe('1h 4m');
    expect(elapsed(-5)).toBe('0s');
  });
});

describe('title bar: the window counts', () => {
  it('counts what needs you, and leaves stopped tunnels out', () => {
    const tabs = [
      { key: 1, state: 'running' },
      { key: 2, state: 'disconnected' },
      { key: 3, state: 'failed' },
      { key: 4, state: 'closed' },
      { key: 5, state: 'running', notice: { kind: 'done' } },
      // A Files tab: not a session.
      { key: 6, kind: 'files', state: 'idle' },
    ];
    const tunnels = [{ state: 'running' as const }, { state: 'reconnecting' as const }, { state: 'stopped' as const }, { state: 'failed' as const }];
    const c = counts(tabs, tunnels);
    expect(c.sessions).toBe(5);
    expect(c.down.map((t) => t.key)).toEqual([2, 3]);
    expect(c.notices.map((t) => t.key)).toEqual([5]);
    expect(c.tunnels.wanted).toBe(3);
    expect(c.tunnels.up).toBe(1);
    expect(c.tunnels.problems).toHaveLength(2);
    expect(c.problems).toBe(5);
    expect(counts([{ key: 1, state: 'running' }], []).problems).toBe(0);
  });
});

describe('title bar: trimming when the bar is narrow', () => {
  const w: Widths = {
    pill: 80,
    host: 130,
    user: 50,
    path: { full: 150, middle: 90, last: 70 },
    cmd: { full: 160, time: 60 },
    chips: { full: 300, compact: 120, merged: 40 },
    gap: 8,
    between: 16,
  };

  it('adds up the pieces of a step, with the gaps', () => {
    // 80 + (130 + 50) + 150 + 160, three gaps, the space between, the chips.
    expect(need(LADDER[0], w)).toBe(80 + 180 + 150 + 160 + 3 * 8 + 16 + 300);
    const last = LADDER[LADDER.length - 1];
    expect(need(last, w)).toBe(130 + 16 + 40);
    // Nothing on the right: no space between.
    expect(need(LADDER[0], { ...w, chips: { full: 0, compact: 0, merged: 0 } })).toBe(80 + 180 + 150 + 160 + 3 * 8);
  });

  it('every step is shorter than the one before', () => {
    for (let i = 1; i < LADDER.length; i++) expect(need(LADDER[i], w)).toBeLessThan(need(LADDER[i - 1], w));
  });

  it('takes the first step that fits, the last when none does', () => {
    expect(pickStep(w, 2000, 0)).toBe(0);
    const fits = (i: number) => pickStep(w, need(LADDER[i], w), i);
    for (let i = 0; i < LADDER.length; i++) expect(fits(i)).toBe(i);
    expect(pickStep(w, 50, 0)).toBe(LADDER.length - 1);
  });

  it('goes back to a longer step only with room to spare', () => {
    const room = need(LADDER[2], w);
    // Already shorter (step 4): exactly enough room for step 2 is not enough to go back.
    expect(pickStep(w, room, 4)).toBe(3);
    expect(pickStep(w, room + 12, 4)).toBe(2);
    // Coming from a longer step, exactly enough is enough.
    expect(pickStep(w, room, 0)).toBe(2);
  });

  it('never drops the host: the last step still has it', () => {
    const last = LADDER[LADDER.length - 1];
    expect(last.path).toBe('none');
    expect(last.cmd).toBe('none');
    expect(need(last, w)).toBeGreaterThanOrEqual(w.host);
  });
});
