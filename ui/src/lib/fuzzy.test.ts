import { describe, expect, it } from 'vitest';
import { fuzzy, rank } from './fuzzy';

describe('fuzzy', () => {
  it('matches characters in order', () => {
    expect(fuzzy('pdb', 'prod-db-1')).not.toBeNull();
    expect(fuzzy('bdp', 'prod-db-1')).toBeNull();
  });
  it('prefers prefixes, then word starts, then scattered matches', () => {
    const prefix = fuzzy('prox', 'proxmox')!.score;
    const word = fuzzy('db', 'prod-db-1')!.score;
    const scattered = fuzzy('pmx', 'proxmox')!.score;
    expect(prefix).toBeGreaterThan(word);
    expect(word).toBeGreaterThan(scattered);
  });
  it('reports positions for highlighting', () => {
    expect(fuzzy('db', 'prod-db-1')!.positions).toEqual([5, 6]);
  });
});

describe('rank', () => {
  const hosts = [
    { alias: 'gbox', hostName: '10.31.0.36' },
    { alias: 'git.example.lan', hostName: '10.31.0.33' },
    { alias: 'proxmox', hostName: '10.31.0.10' },
  ];
  it('ranks by the best field, names first', () => {
    const r = rank('g', hosts, (h) => [h.alias, h.hostName]);
    expect(r.map((x) => x.item.alias)).toEqual(['gbox', 'git.example.lan']);
  });
  it('finds a host by its address', () => {
    const r = rank('0.10', hosts, (h) => [h.alias, h.hostName]);
    expect(r[0].item.alias).toBe('proxmox');
    expect(r[0].field).toBe(1);
  });
});
