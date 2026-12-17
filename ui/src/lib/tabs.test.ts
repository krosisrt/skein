import { createPanes } from '@krosis/theme-kit';
import { beforeEach, describe, expect, it } from 'vitest';
import { broadcastTargets, tabs, uniqueTitle, type PaneRef, type Tab } from './tabs.svelte';

describe('uniqueTitle', () => {
  it('numbers repeated hosts like the mockup', () => {
    expect(uniqueTitle('prod-db-1', [])).toBe('prod-db-1');
    expect(uniqueTitle('prod-db-1', ['prod-db-1'])).toBe('prod-db-1 (2)');
    expect(uniqueTitle('prod-db-1', ['prod-db-1', 'prod-db-1 (2)'])).toBe('prod-db-1 (3)');
  });
});

describe('broadcastTargets', () => {
  const t = (key: number, inBroadcast: boolean, state: Tab['state'] = 'running') => ({ key, inBroadcast, state }) as Tab;
  it('included running tabs other than the one typed in', () => {
    const all = [t(1, true), t(2, true), t(3, false), t(4, true, 'disconnected')];
    expect(broadcastTargets(all, 1).map((x) => x.key)).toEqual([2]);
  });
});

describe('panes with their own tabs (SKEIN-18)', () => {
  beforeEach(() => {
    tabs.tabs = [];
    tabs.restore(createPanes<PaneRef>());
    tabs.broadcast = false;
  });
  const keys = (pane: string) => tabs.tabsOf(pane).map((t) => t.title);

  it('opens new sessions as tabs of the focused pane', () => {
    tabs.open('local', null, 'shell');
    tabs.open('ssh', 'buildbox', 'buildbox');
    expect(tabs.panes).toEqual(['p1']);
    expect(keys('p1')).toEqual(['shell', 'buildbox']);
    expect(tabs.current?.title).toBe('buildbox');
  });

  it('opens beside, moves a tab to another pane, and splits one out; sessions are untouched', () => {
    const a = tabs.open('local', null, 'shell');
    const b = tabs.open('ssh', 'buildbox', 'buildbox');
    const c = tabs.open('ssh', 'prod', 'prod', null, { side: 'right' });
    expect(tabs.panes).toEqual(['p1', 'p2']);
    expect(tabs.focus).toBe('p2');
    tabs.moveTab(a.key, 'p2', 0);
    expect(keys('p2')).toEqual(['shell', 'prod']);
    expect(tabs.splitOut(b.key, 'p2', 'down')).toBe('p3');
    // p1 lost its last tab and went; the moved sessions are the same records.
    expect(tabs.panes).toEqual(['p2', 'p3']);
    expect(tabs.byKey(b.key)).toBe(b);
    expect(tabs.byKey(c.key)?.title).toBe('prod');
  });

  it('refuses a lone tab onto its own pane, and checks room', () => {
    const a = tabs.open('local', null, 'shell');
    expect(tabs.splitOut(a.key, 'p1', 'right')).toBeNull();
    expect(tabs.room('p1', 'right', { w: 1000, h: 600 })).toBe(true);
    expect(tabs.room('p1', 'right', { w: 300, h: 600 })).toBe(false);
    expect(tabs.room('p1', 'right', { w: 1000, h: 600 }, a.key)).toBe(false);
  });

  it('closes a tab: the pane goes with its last one, never the last pane', () => {
    const a = tabs.open('local', null, 'shell');
    const b = tabs.open('ssh', 'buildbox', 'buildbox', null, { side: 'right' });
    tabs.remove(b.key);
    expect(tabs.panes).toEqual(['p1']);
    expect(tabs.focus).toBe('p1');
    tabs.remove(a.key);
    expect(tabs.panes).toEqual(['p1']);
    expect(tabs.tabs).toEqual([]);
  });

  it('⌘1–9 and next/previous stay in the focused pane', () => {
    tabs.open('local', null, 'one');
    tabs.open('local', null, 'two');
    tabs.open('local', null, 'three');
    tabs.open('local', null, 'other', null, { side: 'right' });
    tabs.focusPane('p1');
    tabs.select(0);
    expect(tabs.current?.title).toBe('one');
    tabs.step(-1);
    expect(tabs.current?.title).toBe('three');
    tabs.select(8);
    expect(tabs.current?.title).toBe('three');
    tabs.move('right');
    expect(tabs.current?.title).toBe('other');
  });

  it('closes the others of a pane at once', () => {
    const a = tabs.open('local', null, 'a');
    tabs.open('local', null, 'b');
    tabs.open('local', null, 'c');
    expect(tabs.others(a.key).length).toBe(2);
    tabs.removeMany('p1', tabs.others(a.key));
    expect(keys('p1')).toEqual(['a']);
    expect(tabs.tabs.length).toBe(1);
  });

  it('lays the panes out without closing a session, and shows each pane’s active one', () => {
    tabs.open('local', null, 'a');
    tabs.open('local', null, 'b');
    tabs.layout('grid');
    expect(tabs.panes.length).toBe(4);
    expect(tabs.tabs.length).toBe(2);
    expect([...tabs.shown.values()]).toEqual(['p1']);
  });

  it('leaves a session opened while broadcasting out', () => {
    tabs.open('local', null, 'a');
    tabs.setBroadcast(true);
    const b = tabs.open('local', null, 'b');
    expect(b.inBroadcast).toBe(false);
  });
});
