import { describe, expect, it } from 'vitest';
import { parse, serialize, type Workspace } from './workspace';

const zsh = { kind: 'local' as const, target: null, title: 'zsh' };
const lab = { kind: 'ssh' as const, target: 'buildbox', title: 'buildbox' };
const prod = { kind: 'ssh' as const, target: 'prod', title: 'prod' };

describe('workspace (v3: panes with their own tabs)', () => {
  it('round-trips the panes, their tabs, the active ones and the focus', () => {
    const w: Workspace = {
      tree: { dir: 'row', ratio: 0.3, a: { leaf: 'p1' }, b: { leaf: 'p2' } },
      panes: { p1: { tabs: [zsh, lab], active: 1 }, p2: { tabs: [prod], active: 0 } },
      focus: 'p2',
    };
    expect(parse(serialize(w))).toEqual(w);
  });

  it('drops what is not a session and refuses unsafe targets', () => {
    const bad = { kind: 'ssh', target: '-oProxyCommand=x', title: 'x' };
    const w = { v: 3, tree: { leaf: 'p1' }, panes: { p1: { tabs: [bad, lab, { kind: 'ftp' }], active: 9 } }, focus: 'p7' };
    expect(parse(JSON.stringify(w))).toEqual({ tree: { leaf: 'p1' }, panes: { p1: { tabs: [lab], active: 0 } }, focus: 'p1' });
    expect(parse(JSON.stringify({ v: 3, tree: { leaf: 'p1' }, panes: { p1: { tabs: [bad] } } }))).toBeNull();
    expect(parse(JSON.stringify({ v: 3, tree: { leaf: 'p2' }, panes: { p1: { tabs: [lab] } } }))).toBeNull();
  });

  it("keeps a local tab's profile or command by name, and refuses an unsafe one (SKEIN-46)", () => {
    const work = { kind: 'local' as const, target: 'work', title: 'Work' };
    const w: Workspace = { tree: { leaf: 'p1' }, panes: { p1: { tabs: [zsh, work], active: 1 } }, focus: 'p1' };
    expect(parse(serialize(w))).toEqual(w);
    const bad = { v: 3, tree: { leaf: 'p1' }, panes: { p1: { tabs: [{ kind: 'local', target: '-x y', title: 'x' }], active: 0 } }, focus: 'p1' };
    expect(parse(JSON.stringify(bad))?.panes.p1.tabs[0]).toEqual({ kind: 'local', target: null, title: 'x' });
  });

  it('converts v2: the shown strip tab keeps its splits, the others join the first pane', () => {
    const v2 = {
      v: 2,
      groups: [
        { layout: { leaf: zsh }, focus: 0 },
        { layout: { dir: 'row', ratio: 0.4, a: { leaf: lab }, b: { leaf: prod } }, focus: 1 },
        { layout: { leaf: { ...zsh, title: 'zsh (2)' } }, focus: 0 },
      ],
      active: 1,
    };
    expect(parse(JSON.stringify(v2))).toEqual({
      tree: { dir: 'row', ratio: 0.4, a: { leaf: 'p1' }, b: { leaf: 'p2' } },
      panes: {
        p1: { tabs: [lab, zsh, { ...zsh, title: 'zsh (2)' }], active: 0 },
        p2: { tabs: [prod], active: 0 },
      },
      focus: 'p2',
    });
  });

  it('converts v1 (a flat list) into one pane', () => {
    expect(parse(JSON.stringify({ tabs: [zsh, lab], active: 1 }))).toEqual({
      tree: { leaf: 'p1' },
      panes: { p1: { tabs: [zsh, lab], active: 1 } },
      focus: 'p1',
    });
  });

  it('reads nothing from nothing', () => {
    expect(parse('not json')).toBeNull();
    expect(parse(null)).toBeNull();
    expect(parse('{"groups":[]}')).toBeNull();
  });
});
