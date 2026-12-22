import { describe, expect, it } from 'vitest';
import { agoText, blockLines, commandLine, envText, ftpUrl, groupHosts, joinWords, kindTag, needsReview, ownerText, parseEnv, routeLine, runsHere, runsText, splitWords, stateText, viaText, type Host } from './hosts.svelte';

const h = (alias: string, group: string | null): Host => ({
  alias,
  aliases: [],
  file: '~/.ssh/config',
  line: 1,
  group,
  notes: [],
  options: [],
  hostName: null,
  user: null,
  port: null,
  proxyJump: null,
  tabColor: null,
  icon: null,
  iconColor: null,
  textColor: null,
  title: null,
});

describe('groupHosts', () => {
  it('keeps config order, ungrouped hosts first', () => {
    const g = groupHosts([h('proxmox', 'Proxmox host'), h('git.example.lan', null), h('gpu1', 'Bare hosts'), h('coder', 'Bare hosts')]);
    expect(g.map((x) => [x.name, x.hosts.map((y) => y.alias)])).toEqual([
      ['Hosts', ['git.example.lan']],
      ['Proxmox host', ['proxmox']],
      ['Bare hosts', ['gpu1', 'coder']],
    ]);
  });
});

describe('groupHosts with folders (SKEIN-62)', () => {
  const names = (g: ReturnType<typeof groupHosts>) => g.map((x) => [x.name, x.hosts.map((y) => y.alias)]);
  it('lists every folder in its order, empty ones too, wherever its hosts come', () => {
    const list = [h('b', 'Lab'), h('a', 'Rack'), h('c', null)];
    expect(names(groupHosts(list, ['Rack', 'Empty', 'Lab']))).toEqual([
      ['Hosts', ['c']],
      ['Rack', ['a']],
      ['Empty', []],
      ['Lab', ['b']],
    ]);
  });
  it('puts a folder it was not told of last', () => {
    expect(names(groupHosts([h('a', 'Old'), h('b', 'Rack')], ['Rack']))).toEqual([
      ['Rack', ['b']],
      ['Old', ['a']],
    ]);
  });
});

describe('jump-host routes (SKEIN-26)', () => {
  it('says the way in words', () => {
    const hop = (label: string) => ({ label, target: label });
    expect(viaText({ hops: [hop('bastion-0'), hop('bastion-1')], proxyCommand: false })).toBe('via bastion-0, bastion-1');
    expect(viaText({ hops: [], proxyCommand: true })).toBe('via a proxy command');
    // Until ssh -G has answered: the host's own ProxyJump line.
    expect(viaText(undefined, 'bastion-1')).toBe('via bastion-1');
    expect(viaText(undefined, null)).toBe('');
    expect(routeLine(['bastion-1'], 'prod-db-1')).toBe('you → bastion-1 → prod-db-1');
    expect(routeLine([], 'prod-db-1')).toBe('');
  });
});

describe('the connection store in the list (SKEIN-40)', () => {
  const f = { hostName: '10.40.2.11', user: 'postgres', port: 22, identityFile: '', proxyJump: 'bastion-1' };
  it('previews the block Skein writes, as write.rs writes it (no port 22, no empty line)', () => {
    expect(blockLines('prod-db-1', f)).toEqual(['Host prod-db-1', '  HostName 10.40.2.11', '  User postgres', '  ProxyJump bastion-1']);
    expect(blockLines('x', { hostName: 'a', port: 2222 })).toEqual(['Host x', '  HostName a', '  Port 2222']);
  });
  it('previews the command line of a Skein-only host', () => {
    expect(commandLine('prod-db-1', f)).toBe('ssh -o HostName=10.40.2.11 -o User=postgres -o ProxyJump=bastion-1 prod-db-1');
    expect(commandLine('', {})).toBe('ssh <name>');
  });
  it('says where a host is kept and why it is marked', () => {
    expect(ownerText('skein')).toMatch(/Skein only/);
    expect(ownerText(undefined)).toBe('~/.ssh/config');
    expect(needsReview({ state: 'in_step' })).toBe(false);
    expect(needsReview({ state: 'missing' })).toBe(true);
    expect(needsReview({ state: null })).toBe(false);
    expect(stateText({ alias: 'db', state: 'missing' })).toMatch(/db is no longer in ~\/\.ssh\/config/);
    expect(stateText({ alias: 'db', state: 'in_step' })).toBe('');
  });
  it('says when a host was last opened', () => {
    const now = new Date('2026-12-15T12:00:00Z');
    expect(agoText('2026-12-15T11:59:50Z', now)).toBe('just now');
    expect(agoText('2026-12-15T11:30:00Z', now)).toBe('30 min ago');
    expect(agoText('2026-12-15T09:00:00Z', now)).toBe('3 hours ago');
    expect(agoText('2026-12-14T10:00:00Z', now)).toBe('yesterday');
    expect(agoText(null, now)).toBe('');
    expect(agoText('nonsense', now)).toBe('');
  });
});

describe('connection kinds (SKEIN-46)', () => {
  it('splits a command line into words as a shell would quote them, without a shell', () => {
    expect(splitWords('kubectl exec -it web-0 -- bash')).toEqual(['kubectl', 'exec', '-it', 'web-0', '--', 'bash']);
    expect(splitWords(`sh -c 'echo "a b"; ls'`)).toEqual(['sh', '-c', 'echo "a b"; ls']);
    expect(splitWords('a\\ b "" c')).toEqual(['a b', '', 'c']);
    expect(splitWords('  ')).toEqual([]);
  });
  it('joins words back so they split the same', () => {
    for (const words of [['ls', '-la'], ['sh', '-c', 'echo "a b"; ls'], ["it's", ''], ['~/bin/x', 'a=b']]) {
      expect(splitWords(joinWords(words))).toEqual(words);
    }
    expect(joinWords(['kubectl', 'exec', '-it', 'web-0'])).toBe('kubectl exec -it web-0');
  });
  it('reads NAME=value lines and refuses anything else', () => {
    expect(parseEnv('AWS_PROFILE=work\n# a note\n\nA_1=x=y')).toEqual({ AWS_PROFILE: 'work', A_1: 'x=y' });
    expect(() => parseEnv('not a line')).toThrow();
    expect(() => parseEnv('1A=x')).toThrow();
    expect(envText({ A: '1', B: '2' })).toBe('A=1\nB=2');
  });
  it('names the kinds and says what they run', () => {
    expect([kindTag('ssh'), kindTag('mosh'), kindTag('local'), kindTag('command'), kindTag(undefined)]).toEqual(['', 'MOSH', 'SHELL', 'CMD', '']);
    // A file host (SKEIN-41): its tag says whether it is encrypted.
    expect(kindTag('ftp', { host: 'nas', user: 'b', tls: 'explicit' })).toBe('FTPS');
    expect(kindTag('ftp', { host: 'nas', user: 'b', tls: 'none' })).toBe('FTP');
    expect(ftpUrl({ host: '10.20.0.12', port: 990, user: 'backup', tls: 'implicit', start: '/volume1' })).toBe('ftps://backup@10.20.0.12/volume1');
    expect(ftpUrl({ host: 'cam', port: 2121, user: 'admin', tls: 'none' })).toBe('ftp://admin@cam:2121');
    expect(ftpUrl({ host: '', user: '', tls: 'explicit', start: 'up' })).toBe('ftps://<address>/up');
    expect([runsHere('local'), runsHere('command'), runsHere('mosh'), runsHere(undefined)]).toEqual([true, true, false, false]);
    expect(runsText('command', { program: 'docker', args: ['exec', '-it', 'web', 'sh'] })).toBe('docker exec -it web sh');
    expect(runsText('local', { cwd: '~/work' })).toBe('$SHELL -l in ~/work');
    expect(runsText('local', { shell: '/bin/zsh', args: ['-i'] })).toBe('/bin/zsh -i');
  });
});
