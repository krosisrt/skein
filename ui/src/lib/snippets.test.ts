import { describe, expect, it } from 'vitest';
import type { AliasData, MacroData } from './macroEdit';
import {
  aliasLibrary,
  aliasTypeText,
  library,
  newAliasProblem,
  preview,
  search,
  searchAliases,
  sendsSecret,
  typeRefusal,
  withNewAlias,
  withoutFinalEnter,
} from './snippets';

const m = (name: string, rest: Partial<MacroData> = {}): MacroData => ({ name, bar: false, steps: [{ send: `${name}\r` }], ...rest });

const FILES = [
  { file: 'tail', macro: m('tail', { description: 'Follow the app log', steps: [{ send: 'tail -f /var/log/app.log\r' }] }) },
  { file: 'pg', macro: m('pg-activity', { hosts: ['db-*'], steps: [{ send: 'psql\r' }, { wait_for: 'postgres=#', timeout_s: 5 }] }) },
  { file: 'broken', macro: null },
  { file: 'disk', macro: m('disk', { keys: 'Ctrl+Alt+D', steps: [{ send: 'df -h\r' }] }) },
  { file: 'sudo', macro: m('sudo', { steps: [{ send: 'sudo -v\r' }, { send: '{{secret:prod-sudo}}\r' }] }) },
];

describe('snippets', () => {
  it("puts the tab's macros first, each group by name, and skips a file it could not read", () => {
    const lib = library(FILES, ['tail', 'disk']);
    expect(lib.map((s) => [s.macro.name, s.here])).toEqual([
      ['disk', true],
      ['tail', true],
      ['pg-activity', false],
      ['sudo', false],
    ]);
    expect(lib.find((s) => s.macro.name === 'pg-activity')?.where).toBe('db-*');
    expect(lib[0].where).toBe('everywhere');
  });

  it('searches name, description, keys and what it sends; this tab first', () => {
    const lib = library(FILES, ['tail', 'disk']);
    expect(search(lib, '').length).toBe(4);
    expect(search(lib, 'app log').map((s) => s.macro.name)).toEqual(['tail']);
    expect(search(lib, 'df').map((s) => s.macro.name)).toEqual(['disk']);
    expect(search(lib, 'ctrl+alt').map((s) => s.macro.name)).toEqual(['disk']);
    expect(search(lib, 'psql').map((s) => s.macro.name)).toEqual(['pg-activity']);
    // A match here comes before a better one elsewhere.
    const both = library([{ file: 'a', macro: m('ls') }, { file: 'b', macro: m('lsblk') }], ['lsblk']);
    expect(search(both, 'ls').map((s) => s.macro.name)).toEqual(['lsblk', 'ls']);
  });

  it('shows the first thing a macro sends, without its Enter', () => {
    expect(preview(FILES[0].macro!)).toBe('tail -f /var/log/app.log');
    expect(preview(m('x', { steps: [{ sleep: 1 }, { send: 'a\tb\r' }] }))).toBe('a\\tb');
    expect(preview(m('x', { steps: [{ sleep: 1 }] }))).toBe('');
  });

  it('types only a macro of sends with no secret', () => {
    expect(typeRefusal(FILES[0].macro!)).toBeNull();
    expect(typeRefusal(FILES[1].macro!)).toMatch(/waits or pauses/);
    expect(sendsSecret(FILES[4].macro!)).toBe(true);
    expect(typeRefusal(FILES[4].macro!)).toMatch(/secret/);
    expect(withoutFinalEnter('ls -la\r')).toBe('ls -la');
    expect(withoutFinalEnter('a\rb\r\n')).toBe('a\rb');
    expect(withoutFinalEnter('no enter')).toBe('no enter');
  });
});

describe('snippets: aliases (SKEIN-49)', () => {
  const ALIASES: AliasData[] = [
    { name: 'lls', expansion: 'ls -lathr' },
    { name: 'logs', expansion: 'journalctl -fu {{1}} -n {{2}}', groups: ['prod'] },
    { name: 'lls', expansion: 'ls -la --color', hosts: ['web-1'] },
    { name: 'k', expansion: 'kubectl', hosts: ['ops-*'] },
  ];

  it('lists the ones that expand in this tab first, matched with their place', () => {
    // On web-1 its own lls wins over the one for every session.
    const lib = aliasLibrary(ALIASES, [ALIASES[2], ALIASES[1]]);
    expect(lib.map((a) => [a.alias.name, a.here, a.where])).toEqual([
      ['lls', true, 'web-1'],
      ['logs', true, 'group prod'],
      ['k', false, 'ops-*'],
      ['lls', false, 'everywhere'],
    ]);
  });

  it('finds them by word or expansion', () => {
    const lib = aliasLibrary(ALIASES, [ALIASES[0]]);
    expect(searchAliases(lib, 'kube').map((a) => a.alias.name)).toEqual(['k']);
    expect(searchAliases(lib, 'journal').map((a) => a.alias.name)).toEqual(['logs']);
    expect(searchAliases(lib, '')).toHaveLength(4);
  });

  it('a click types the expansion, up to the first word it takes', () => {
    expect(aliasTypeText('ls -lathr')).toBe('ls -lathr');
    expect(aliasTypeText('journalctl -fu {{1}} -n {{2}}')).toBe('journalctl -fu ');
  });

  it('adds one for every session or this host, not a second with the same word and place', () => {
    expect(newAliasProblem('lls', 'ls -l', null, ALIASES)).toBe('lls is already an alias for every session (ls -lathr): edit it in Settings.');
    expect(newAliasProblem('lls', 'ls -l', 'web-1', ALIASES)).toMatch(/already an alias for web-1/);
    expect(newAliasProblem('lls', 'ls -l', 'web-2', ALIASES)).toBeNull();
    expect(newAliasProblem('two words', 'x', null, ALIASES)).toBe('One word, not starting with \\.');
    expect(newAliasProblem('gs', '  ', null, ALIASES)).toBe('What does it expand to?');
    expect(withNewAlias([], ' gs ', ' git status ', null)).toEqual([{ name: 'gs', expansion: 'git status' }]);
    expect(withNewAlias(ALIASES.slice(0, 1), 'gs', 'git status', 'web-1').at(-1)).toEqual({ name: 'gs', expansion: 'git status', hosts: ['web-1'] });
  });
});
