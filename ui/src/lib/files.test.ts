import { describe, expect, it } from 'vitest';
import { conflicts, crumbs, expandHome, humanSize, join, nextSelection, osc7Path, parent, shellQuote, shortDate, titleCwd, visible, type Entry } from './files';

const e = (name: string, dir = false): Entry => ({ name, dir, link: false, size: 0, modified: null, mode: null });

describe('the Files panel', () => {
  it('reads the directory from the title stock bash sets (SKEIN-37)', () => {
    // Debian / Ubuntu ~/.bashrc: "\u@\h: \w".
    expect(titleCwd('pg@db1: ~/backups')).toBe('~/backups');
    expect(titleCwd('pg@db1: ~')).toBe('~');
    expect(titleCwd('root@web-2: /var/log/nginx')).toBe('/var/log/nginx');
    expect(titleCwd('(jail)pg@db1: /srv')).toBe('/srv');
    // RHEL /etc/bashrc: "user@host:~/dir", no space.
    expect(titleCwd('alma@rhel9:~/src')).toBe('~/src');
    expect(titleCwd('me@mac: /Users/me/My Files')).toBe('/Users/me/My Files');
    // Anything else is not a directory.
    expect(titleCwd('vim')).toBeNull();
    expect(titleCwd('notes.txt (~/docs) - VIM')).toBeNull();
    expect(titleCwd('htop')).toBeNull();
    expect(titleCwd('pg@db1: ~/.../deep/dir')).toBeNull();
    expect(titleCwd('pg@db1: ~other/x')).toBeNull();
    expect(titleCwd('')).toBeNull();
  });

  it('puts a ~ under the home the panel opened at', () => {
    expect(expandHome('~', '/home/pg')).toBe('/home/pg');
    expect(expandHome('~/backups', '/home/pg')).toBe('/home/pg/backups');
    expect(expandHome('/srv', null)).toBe('/srv');
    expect(expandHome('~/x', null)).toBeNull();
    expect(expandHome(null, '/home/pg')).toBeNull();
  });

  it('walks remote paths', () => {
    expect(join('/var/log', 'syslog')).toBe('/var/log/syslog');
    expect(join('/', 'etc')).toBe('/etc');
    expect(parent('/var/log/')).toBe('/var');
    expect(parent('/var')).toBe('/');
    expect(parent('/')).toBe('/');
    expect(crumbs('/var/log')).toEqual([
      { name: '/', path: '/' },
      { name: 'var', path: '/var' },
      { name: 'log', path: '/var/log' },
    ]);
  });

  it('says sizes and dates in words', () => {
    expect(humanSize(512)).toBe('512 B');
    expect(humanSize(2_200_000)).toBe('2.1 MB');
    expect(humanSize(15 * 1024 ** 3)).toBe('15 GB');
    const now = new Date(2026, 11, 13, 16, 0);
    expect(shortDate(new Date(2026, 11, 13, 15, 40).getTime() / 1000, now)).toBe('13 Dec 15:40');
    expect(shortDate(new Date(2025, 0, 2).getTime() / 1000, now)).toBe('2 Jan 2025');
    expect(shortDate(null, now)).toBe('');
  });

  it('reads the shell directory from OSC 7', () => {
    expect(osc7Path('file://db1/var/log/postgresql')).toBe('/var/log/postgresql');
    expect(osc7Path('file:///home/pg/My%20Files')).toBe('/home/pg/My Files');
    expect(osc7Path('http://x/y')).toBeNull();
    expect(osc7Path('file://host')).toBeNull();
  });

  it('quotes a path for cd here', () => {
    expect(shellQuote('/srv/it\'s here')).toBe("'/srv/it'\\''s here'");
  });

  it('selects one, a run with Shift, one more or less with ⌘ (Ctrl on Linux)', () => {
    const names = ['a', 'b', 'c', 'd', 'e'];
    let s = nextSelection(names, [], null, 'b', false, false);
    expect(s).toEqual({ picked: ['b'], anchor: 'b' });
    s = nextSelection(names, s.picked, s.anchor, 'd', true, false);
    expect(s).toEqual({ picked: ['b', 'c', 'd'], anchor: 'b' });
    // Back up from the same anchor: the run follows.
    expect(nextSelection(names, s.picked, s.anchor, 'a', true, false).picked).toEqual(['a', 'b']);
    s = nextSelection(names, s.picked, s.anchor, 'c', false, true);
    expect(s).toEqual({ picked: ['b', 'd'], anchor: 'c' });
    s = nextSelection(names, s.picked, s.anchor, 'e', false, true);
    expect(s.picked).toEqual(['b', 'd', 'e']);
    // Shift with ⌘ adds the run to what is picked.
    expect(nextSelection(names, ['a'], 'c', 'e', true, true).picked).toEqual(['a', 'c', 'd', 'e']);
    // Shift with no anchor: one alone.
    expect(nextSelection(names, [], null, 'c', true, false)).toEqual({ picked: ['c'], anchor: 'c' });
  });

  it('finds the names a drop would replace, and hides dot files', () => {
    expect(conflicts(['/Users/me/a.txt', '/Users/me/dir/'], [e('a.txt'), e('dir', true), e('b')])).toEqual(['a.txt', 'dir']);
    expect(visible([e('.bashrc'), e('a')], false).map((x) => x.name)).toEqual(['a']);
    expect(visible([e('.bashrc'), e('a')], true)).toHaveLength(2);
  });
});
