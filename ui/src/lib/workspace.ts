/**
 * Workspace restore (DESIGN §11): the window's panes and their tabs, saved as they change and
 * reopened at start. Kept in the window's storage (a per-machine convenience; no secrets, no
 * output). v3 is theme-kit's saved pane model (SKEIN-18). The older formats are still read and
 * converted (DESIGN §11, "Workspace"): v2, a strip of tabs each holding a tree, keeps the shown
 * tab's tree as panes and puts every other tab's sessions in the first pane; v1, a flat list,
 * becomes one pane.
 */
import { leaves, MAX_DEPTH, mapLeaves, parseTree, type SavedPanes, type Tree } from '@krosis/theme-kit';

export interface SavedTab {
  /** 'files': a Files tab (SKEIN-41), reopened on its host's files. */
  kind: 'local' | 'ssh' | 'files';
  target: string | null;
  title: string;
}

export type Workspace = SavedPanes<SavedTab>;

export const WORKSPACE_KEY = 'skein.workspace';
/** More than this is not a workspace anyone meant to keep. */
const MAX_SESSIONS = 50;

export function serialize(w: Workspace): string {
  return JSON.stringify({ v: 3, ...w });
}

/** A saved session, checked as a typed target is (no spaces, no leading dash). */
function tab(t: unknown): SavedTab | null {
  if (!t || typeof t !== 'object') return null;
  const x = t as SavedTab;
  if (typeof x.title !== 'string') return null;
  // A local tab's target is a profile or a command of the store (SKEIN-46), by name.
  if (x.kind === 'local') {
    const profile = typeof x.target === 'string' && x.target && !/\s/.test(x.target) && !x.target.startsWith('-') ? x.target : null;
    return { kind: 'local', target: profile, title: x.title };
  }
  // An ssh tab, or a Files tab (SKEIN-41) on its host.
  if ((x.kind === 'ssh' || x.kind === 'files') && typeof x.target === 'string' && x.target && !/\s/.test(x.target) && !x.target.startsWith('-')) {
    return { kind: x.kind, target: x.target, title: x.title };
  }
  return null;
}

/** A v2 tree of sessions; a bad leaf drops out and its sibling takes its place. */
function oldTree(n: unknown, depth: number, count: { n: number }): Tree<SavedTab> | null {
  if (!n || typeof n !== 'object' || depth > MAX_DEPTH) return null;
  if ('leaf' in n) {
    if (count.n >= MAX_SESSIONS) return null;
    const t = tab((n as { leaf: unknown }).leaf);
    if (t) count.n++;
    return t ? { leaf: t } : null;
  }
  const s = n as { dir?: unknown; ratio?: unknown; a?: unknown; b?: unknown };
  if (s.dir !== 'row' && s.dir !== 'col') return null;
  const a = oldTree(s.a, depth + 1, count);
  const b = oldTree(s.b, depth + 1, count);
  if (!a) return b;
  if (!b) return a;
  const r = Number(s.ratio);
  return { dir: s.dir, ratio: Number.isFinite(r) ? Math.min(0.9, Math.max(0.1, r)) : 0.5, a, b };
}

const index = (v: unknown, length: number) => {
  const n = Number(v);
  return Number.isInteger(n) && n >= 0 && n < length ? n : 0;
};

function fromV3(raw: { tree?: unknown; panes?: unknown; focus?: unknown }): Workspace | null {
  const saved = raw.panes;
  if (!saved || typeof saved !== 'object') return null;
  const byId = saved as Record<string, { tabs?: unknown; active?: unknown } | undefined>;
  const tree = parseTree<string>(raw.tree, (l) => (typeof l === 'string' && /^p\d+$/.test(l) && byId[l] ? l : null));
  if (!tree) return null;
  const count = { n: 0 };
  const panes: Workspace['panes'] = {};
  for (const id of leaves(tree)) {
    const list = Array.isArray(byId[id]?.tabs) ? (byId[id]?.tabs as unknown[]) : [];
    const tabs: SavedTab[] = [];
    for (const t of list) {
      const ok = count.n < MAX_SESSIONS ? tab(t) : null;
      if (ok) {
        tabs.push(ok);
        count.n++;
      }
    }
    panes[id] = { tabs, active: index(byId[id]?.active, tabs.length) };
  }
  if (count.n === 0) return null;
  const focus = typeof raw.focus === 'string' && panes[raw.focus] ? raw.focus : (leaves(tree)[0] ?? 'p1');
  return { tree, panes, focus };
}

/** v2: the shown strip tab's tree becomes the panes, one tab each; the other strip tabs'
 *  sessions join the first pane, in order. */
function fromV2(groups: unknown[], active: unknown): Workspace | null {
  const count = { n: 0 };
  const trees: { layout: Tree<SavedTab>; focus: number }[] = [];
  for (const g of groups) {
    const x = g as { layout?: unknown; focus?: unknown } | null;
    const layout = oldTree(x?.layout, 0, count);
    if (layout) trees.push({ layout, focus: index(x?.focus, leaves(layout).length) });
  }
  if (!trees.length) return null;
  const shownAt = index(active, trees.length);
  const shown = trees[shownAt];
  if (!shown) return null;
  let n = 0;
  const panes: Workspace['panes'] = {};
  const tree = mapLeaves(shown.layout, (t) => {
    const id = `p${++n}`;
    panes[id] = { tabs: [t], active: 0 };
    return id;
  });
  const first = panes.p1;
  if (!first) return null;
  trees.forEach((g, i) => {
    if (i !== shownAt) first.tabs.push(...leaves(g.layout));
  });
  return { tree, panes, focus: `p${shown.focus + 1}` };
}

/** A saved workspace, checked, in v3's shape; null for nothing usable. */
export function parse(text: string | null): Workspace | null {
  if (!text) return null;
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return null;
  }
  if (!v || typeof v !== 'object') return null;
  const raw = v as { v?: unknown; tree?: unknown; panes?: unknown; focus?: unknown; groups?: unknown; tabs?: unknown; active?: unknown };
  if (raw.v === 3) return fromV3(raw);
  if (Array.isArray(raw.groups)) return fromV2(raw.groups, raw.active);
  if (Array.isArray(raw.tabs)) {
    // The first format: one session per tab, all in one pane now.
    const tabs = raw.tabs.map(tab).filter((t): t is SavedTab => t !== null).slice(0, MAX_SESSIONS);
    if (!tabs.length) return null;
    return { tree: { leaf: 'p1' }, panes: { p1: { tabs, active: index(raw.active, tabs.length) } }, focus: 'p1' };
  }
  return null;
}
