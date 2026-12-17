import {
  activateTab,
  activeTab,
  applyLayout,
  canSplitPane,
  closeEmptyPane,
  closeTabs,
  createPanes,
  detachTab,
  evenOutPanes,
  focusNeighbourPane,
  focusPane,
  type LayoutName,
  moveTab,
  openTab,
  openTabBeside,
  type PaneModel,
  paneOfTab,
  paneOrder,
  type Side,
  type Size,
  setPaneRatio,
  splitOutTab,
} from '@krosis/theme-kit';
import type { TabState } from './exit';

/** What a tab holds: a local shell, an ssh session, a host's files with no terminal (a Files
 *  tab, SKEIN-41), or a logged session's replay (SKEIN-53). The last two have no session: they
 *  stay 'idle', so nothing that works on sessions counts them. */
export type TabKind = 'local' | 'ssh' | 'files' | 'replay';

/** One tab: a local shell, an ssh session or a Files tab, and how it stands (DESIGN §2a, §3). */
export interface Tab {
  key: number;
  kind: TabKind;
  /** What was typed for ssh: an alias or user@host:port. */
  target: string | null;
  title: string;
  /** The host's tab colour from its settings, for the tab's mark. */
  color: string | null;
  state: TabState;
  /** The backend session while it runs. */
  sessionId: number | null;
  logPath: string | null;
  /** Why the tab is not logged: off for the host, or the log could not be created. */
  logError: string | null;
  /** The log stopped mid-session (a write failed): logPath is where it stopped. */
  logFailed: boolean;
  /** How it ended, shown in the status bar. */
  endText: string | null;
  cols: number;
  rows: number;
  /** Receives broadcast input while broadcast is on (DESIGN §11). */
  inBroadcast: boolean;
  /** Restored at start: connects when first shown, not all at once. */
  deferred: boolean;
  /** A local shell started by `skein run --cwd` (SKEIN-2) starts in this folder. */
  cwd?: string | null;
  /** A live session handed over by another window (SKEIN-19): attached, not opened. */
  adopted?: { sessionId: number; screen: string; logPath: string | null; logError: string | null; user: string; debugPath?: string | null; route?: string[] };
  /** Handed over to another window: its pane's end must not close the session. */
  handedOff?: boolean;
  /** A replay tab's session (SKEIN-53): its host folder and stem in the logs folder. */
  replay?: { host: string; stem: string };
  /** A notice not seen yet (SKEIN-27): this tab's command ended (or went quiet) while it was in
   *  the background, or a highlight trigger acted there (`command`: the rule's name); cleared
   *  when the tab is looked at. */
  notice?: { kind: 'done' | 'failed' | 'quiet' | 'trigger'; exit: number | null; ranMs: number; command: string; at: number } | null;
  /** "Notify When Done" for this tab, over its host's `notices` until it closes; unset: the host's. */
  notify?: boolean;
  /** The jump hosts on the way, you first (SKEIN-26), from the session. */
  route?: string[];
  /** The shell's current directory, from OSC 7 (SKEIN-24: the Files panel follows it). */
  remoteCwd?: string | null;
  /** Debug mode (SKEIN-17): ssh's level 1-3 for this tab's connections (a reconnect too), and
   *  the current connection's debug file, shown in the panel under the terminal. */
  debug?: number;
  debugPath?: string | null;
  /** The background its terminal paints (the host's scheme, at the window's opacity): its tab
   *  joins it when active. */
  bg?: string;
  /** The title bar (SKEIN-44): the user the session logged in as ('' unknown), when it came
   *  up (null while it is not up), the command running in it (null at the prompt), and its
   *  group's warning (`warn`: the group's name and colour; null for none). */
  user?: string;
  connectedAt?: number | null;
  running?: { command: string; since: number } | null;
  warn?: { label: string | null; colour: string | null } | null;
}

/** A tab as the pane model holds it (theme-kit TK9): the session's key, as a string. */
export interface PaneRef {
  id: string;
  pinned?: boolean;
}

/** The smallest pane a split may make: about 20 columns by 4 rows, with its tab row. */
export const MIN_PANE: Size = { w: 170, h: 100 };

/** The tabs that receive what is typed in `from` while broadcasting: included, running, not
 *  `from` itself. */
export function broadcastTargets(all: Tab[], from: number): Tab[] {
  return all.filter((t) => t.key !== from && t.inBroadcast && t.state === 'running');
}

/** `base`, or `base (2)`, `base (3)`… when another tab already has the name (as in the mockup). */
export function uniqueTitle(base: string, taken: string[]): string {
  if (!taken.includes(base)) return base;
  let n = 2;
  while (taken.includes(`${base} (${n})`)) n++;
  return `${base} (${n})`;
}

let nextKey = 1;

/** Sessions handed over to another window (SKEIN-19): their pane's end must not close them. A
 *  plain set, outside the reactive state: the Mac look of 58075ac showed the pane's teardown not
 *  seeing the tab's handedOff flag, and closing the moved session. */
export const handedOffSessions = new Set<number>();
const ref = (key: number): PaneRef => ({ id: String(key) });

/** Where a new session goes: a pane (the focused one by default), a place in its tabs, or a
 *  new pane beside it. */
export interface Where {
  pane?: string;
  index?: number;
  side?: Side;
}

/**
 * The window's sessions (DESIGN §11, SKEIN-18): a tree of panes, each with its own tabs, from
 * theme-kit's pane model. `tabs` holds every session's record, in the order opened; the model
 * holds where each one is.
 */
class TabStore {
  tabs = $state<Tab[]>([]);
  model = $state<PaneModel<PaneRef>>(createPanes<PaneRef>());
  /** Input typed in one tab goes to every included tab of this window (red banner). */
  broadcast = $state(false);

  setBroadcast(on: boolean) {
    this.broadcast = on;
    if (on) for (const t of this.tabs) t.inBroadcast = true;
  }

  byKey(key: number): Tab | undefined {
    return this.tabs.find((t) => t.key === key);
  }

  /** The focused pane's active session: the one with the keys. */
  get current(): Tab | undefined {
    const a = activeTab(this.model);
    return a ? this.byKey(Number(a.id)) : undefined;
  }

  get focus(): string {
    return this.model.focus;
  }

  /** The panes in reading order. */
  get panes(): string[] {
    return paneOrder(this.model);
  }

  paneOf(key: number): string | null {
    return paneOfTab(this.model, String(key));
  }

  /** A pane's sessions, in their tab order. */
  tabsOf(paneId: string): Tab[] {
    const p = this.model.panes[paneId];
    return (p?.tabs ?? []).map((r) => this.byKey(Number(r.id))).filter((t): t is Tab => !!t);
  }

  /** The session each pane shows (its active tab). */
  get shown(): Map<number, string> {
    const out = new Map<number, string>();
    for (const [paneId, p] of Object.entries(this.model.panes)) {
      if (p.activeId !== null) out.set(Number(p.activeId), paneId);
    }
    return out;
  }

  private session(kind: TabKind, target: string | null, baseTitle: string, color: string | null): Tab {
    const tab: Tab = {
      key: nextKey++,
      kind,
      target,
      title: uniqueTitle(
        baseTitle,
        this.tabs.map((t) => t.title),
      ),
      color,
      state: kind === 'files' || kind === 'replay' ? 'idle' : 'starting',
      sessionId: null,
      logPath: null,
      logError: null,
      logFailed: false,
      endText: null,
      cols: 0,
      rows: 0,
      // Opened while broadcasting: left out until included (owner, 2026-11-30, SKEIN-9).
      inBroadcast: !this.broadcast,
      deferred: false,
    };
    this.tabs.push(tab);
    return this.tabs[this.tabs.length - 1];
  }

  /** A new session, focused: a tab of a pane (the focused one by default), or a new pane beside
   *  it. */
  open(kind: TabKind, target: string | null, baseTitle: string, color: string | null = null, where: Where = {}): Tab {
    const tab = this.session(kind, target, baseTitle, color);
    const pane = where.pane && this.model.panes[where.pane] ? where.pane : this.model.focus;
    if (where.side) openTabBeside(this.model, ref(tab.key), pane, where.side);
    else openTab(this.model, ref(tab.key), { pane, index: where.index });
    return tab;
  }

  /** A session restored from a workspace: its record only; the model comes whole. */
  restored(kind: TabKind, target: string | null, baseTitle: string, color: string | null): Tab {
    return this.session(kind, target, baseTitle, color);
  }

  /** The model of a restored workspace (its tab ids are the restored sessions' keys). */
  restore(model: PaneModel<PaneRef>) {
    this.model = model;
  }

  /** Whether a new pane fits beside `pane` (with `moving`: that session's tab moving into it). */
  room(pane: string, side: Side, area: Size, moving?: number): boolean {
    return canSplitPane(this.model, pane, side, {
      area,
      min: MIN_PANE,
      moving: moving === undefined ? undefined : String(moving),
    });
  }

  /** Gives a session the keys (a click in its pane, its tab, a shortcut). */
  focusTab(key: number) {
    activateTab(this.model, String(key));
  }

  focusPane(paneId: string) {
    focusPane(this.model, paneId);
  }

  /** Moves a session's tab to another place, in its pane or another. Its session is untouched. */
  moveTab(key: number, toPane: string, index?: number) {
    moveTab(this.model, String(key), toPane, index);
  }

  /** Moves a session's tab into a new pane beside `at`; null when it cannot (a lone tab onto its
   *  own pane). */
  splitOut(key: number, at: string, side: Side): string | null {
    return splitOutTab(this.model, String(key), at, side);
  }

  /** Closes one session's tab (its pane goes if it was the last there, never the last pane). */
  remove(key: number) {
    detachTab(this.model, String(key));
    const i = this.tabs.findIndex((t) => t.key === key);
    if (i >= 0) this.tabs.splice(i, 1);
  }

  /** The sessions of a pane other than `key` (Close Others). */
  others(key: number): number[] {
    const paneId = this.paneOf(key);
    return paneId ? this.tabsOf(paneId).map((t) => t.key).filter((k) => k !== key) : [];
  }

  /** Drops the tabs of several sessions of one pane at once. */
  removeMany(paneId: string, keys: number[]) {
    closeTabs(
      this.model,
      paneId,
      keys.map(String),
      { remember: false },
    );
    this.tabs = this.tabs.filter((t) => !keys.includes(t.key));
  }

  closeEmptyPane(paneId: string): boolean {
    return closeEmptyPane(this.model, paneId);
  }

  layout(name: LayoutName) {
    applyLayout(this.model, name);
  }

  even(path?: string) {
    evenOutPanes(this.model, path);
  }

  setRatio(path: string, ratio: number) {
    setPaneRatio(this.model, path, ratio);
  }

  /** ⌘⌥ arrows: the keys to the pane next to the focused one. */
  move(towards: Side) {
    focusNeighbourPane(this.model, towards);
  }

  /** ⌘1…⌘9: the focused pane's n-th tab (owner, 2026-12-13). */
  select(index: number) {
    const t = this.model.panes[this.model.focus]?.tabs[index];
    if (t) activateTab(this.model, t.id);
  }

  /** The next or previous tab of the focused pane, round. */
  step(by: 1 | -1) {
    const p = this.model.panes[this.model.focus];
    if (!p || !p.tabs.length) return;
    const i = p.tabs.findIndex((t) => t.id === p.activeId);
    const next = p.tabs[(i + by + p.tabs.length) % p.tabs.length];
    if (next) activateTab(this.model, next.id);
  }
}

export const tabs = new TabStore();
