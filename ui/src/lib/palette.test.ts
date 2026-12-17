import { describe, expect, it } from 'vitest';
import { QUICK_CONNECT_AFTER, commandScore, hostScore, recentTargets } from './palette';

const ita = { name: 'pi-remote', others: ['192.168.50.13', 'Remote site (imported, reachable from the lab LAN)'] };
const gpu1 = { name: 'gpu1', others: ['10.31.0.36', 'Bare hosts'] };
const proxmox = { name: 'proxmox', others: ['10.31.0.10', 'Proxmox host (PVE node)'] };
const caddy = { name: 'caddy', others: ['10.31.0.3', 'LXCs on proxmox'] };

describe('palette ranking (Mac check of f90b895)', () => {
  it('does not let a long group name match scattered letters', () => {
    expect(hostScore('theme', ita)).toBeNull();
    expect(hostScore('tab', ita)).toBeNull();
  });

  it('ranks commands containing the query above hosts matched by a group or address', () => {
    expect(commandScore('theme', 'Theme: dark')!).toBeGreaterThan(hostScore('lab', ita)?.score ?? 0);
  });

  it('puts a name match above hosts found through their group', () => {
    const named = hostScore('prox', proxmox)!.score;
    const viaGroup = hostScore('prox', caddy)!.score;
    expect(named).toBeGreaterThan(viaGroup);
    expect(hostScore('prx', caddy)).toBeNull(); // scattered letters only count in the name
  });

  it('finds a host by its address', () => {
    expect(hostScore('0.36', gpu1)).not.toBeNull();
  });

  it('ranks a command containing the query above a scattered host name (Mac re-check)', () => {
    const statsbox = { name: 'statsbox', others: ['10.31.0.56'] };
    expect(commandScore('tab', 'New local tab')!).toBeGreaterThan(hostScore('tab', statsbox)!.score);
  });

  it('keeps quick connect below matching commands and hosts', () => {
    expect(commandScore('theme', 'Theme: dark')!).toBeGreaterThanOrEqual(QUICK_CONNECT_AFTER);
    expect(hostScore('0.36', gpu1)!.score).toBeGreaterThanOrEqual(QUICK_CONNECT_AFTER);
    expect(commandScore('thm', 'Theme: dark')!).toBeLessThan(QUICK_CONNECT_AFTER);
  });
});

describe('Quick connect recents (SKEIN-40)', () => {
  const recents = [{ target: 'web-1' }, { target: 'me@box:2222' }, { target: 'web-1' }, { target: 'root@10.0.0.9' }, { target: 'db' }];
  const isHost = (t: string) => t === 'web-1' || t === 'db';
  it('lists the last ones opened, each once, newest first, with nothing typed', () => {
    expect(recentTargets(recents, isHost, '')).toEqual(['web-1', 'me@box:2222', 'root@10.0.0.9', 'db']);
    expect(recentTargets(recents, isHost, '', 2)).toEqual(['web-1', 'me@box:2222']);
  });
  it('keeps only typed targets that contain the query (hosts are found by name)', () => {
    expect(recentTargets(recents, isHost, 'box')).toEqual(['me@box:2222']);
    expect(recentTargets(recents, isHost, 'web')).toEqual([]);
    // What is typed exactly is Quick connect's own row.
    expect(recentTargets(recents, isHost, 'me@box:2222')).toEqual([]);
  });
});
