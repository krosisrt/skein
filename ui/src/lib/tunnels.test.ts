import { describe, expect, it } from 'vitest';
import { addressOf, draftProblem, fromDraft, isOn, kindOf, newDraft, toDraft, waitWords, type TunnelInfo } from './tunnels.svelte';

describe('tunnels', () => {
  it('turns a tunnel into a draft and back', () => {
    const pg = { host: 'prod-db-1', name: 'postgres', local: '5432', to: 'localhost:5432' };
    expect(toDraft(pg)).toEqual({ host: 'prod-db-1', name: 'postgres', kind: 'local', port: '5432', to: 'localhost:5432', atStart: false, keepUp: false });
    expect(fromDraft(toDraft(pg))).toEqual(pg);
    const socks = { host: 'bastion', name: 'socks', socks: '1080' };
    expect(kindOf(socks)).toBe('socks');
    // A SOCKS tunnel leads anywhere: a "to" left in the editor is dropped.
    expect(fromDraft({ ...toDraft(socks), to: 'x:1' })).toEqual(socks);
    expect(kindOf({ host: 'h', name: 'n', remote: '3000', to: 'localhost:3000' })).toBe('remote');
  });

  it('gives the address to connect to here', () => {
    expect(addressOf({ host: 'h', name: 'n', local: '5432', to: 'db:5432' })).toBe('localhost:5432');
    expect(addressOf({ host: 'h', name: 'n', socks: '0.0.0.0:1080' })).toBe('0.0.0.0:1080');
    expect(addressOf({ host: 'h', name: 'n', remote: '3000', to: 'localhost:3000' })).toBeNull();
  });

  it('says what is missing before Save', () => {
    const ok = { host: 'prod', name: 'pg', kind: 'local' as const, port: '5432', to: 'db:5432', atStart: false, keepUp: false };
    expect(draftProblem(ok)).toBeNull();
    expect(draftProblem({ ...ok, host: '' })).toContain('host');
    expect(draftProblem({ ...ok, name: ' ' })).toContain('name');
    expect(draftProblem({ ...ok, port: '70000' })).toContain('1 to 65535');
    expect(draftProblem({ ...ok, port: '127.0.0.1:8080' })).toBeNull();
    expect(draftProblem({ ...ok, to: 'db' })).toContain('host:port');
    expect(draftProblem({ ...ok, kind: 'socks', to: '' })).toBeNull();
    expect(draftProblem({ ...ok, to: '[fe80::1]:22' })).toBeNull();
  });

  it('keeps the two boxes, and leaves them out when off (SKEIN-29)', () => {
    const pg = { host: 'prod-db-1', name: 'postgres', local: '5432', to: 'localhost:5432', at_start: true, keep_up: true };
    expect(toDraft(pg)).toMatchObject({ atStart: true, keepUp: true });
    expect(fromDraft(toDraft(pg))).toEqual(pg);
    const off = fromDraft({ ...toDraft(pg), atStart: false, keepUp: false });
    expect('at_start' in off || 'keep_up' in off).toBe(false);
    expect(fromDraft({ ...toDraft(pg), atStart: false })).toEqual({ ...pg, at_start: undefined, keep_up: true });
    expect(newDraft('bastion')).toMatchObject({ host: 'bastion', atStart: false, keepUp: false });
  });

  it('says when a keep-up tunnel tries again', () => {
    const t: TunnelInfo = { host: 'h', name: 'n', local: '1', to: 'a:1', describe: '', state: 'reconnecting', attempt: 3, at: 20_000, error: 'connection lost' };
    expect(waitWords(t, 10_000)).toBe('reconnecting in 10 s (try 3)');
    expect(waitWords(t, 19_100)).toBe('reconnecting in 1 s (try 3)');
    expect(waitWords(t, 25_000)).toBe('reconnecting now (try 3)');
    expect(isOn(t)).toBe(true);
    expect(isOn({ ...t, state: 'starting' }) && isOn({ ...t, state: 'running' })).toBe(true);
    expect(isOn({ ...t, state: 'failed' }) || isOn({ ...t, state: 'stopped' })).toBe(false);
  });
});
