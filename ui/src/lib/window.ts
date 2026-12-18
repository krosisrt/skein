/**
 * This window (SKEIN-19, docs/windows/PLAN.md): its label (`main`, `main-2`, …) and what it
 * starts with. Each terminal window is its own workspace, saved under its own key; a new window
 * starts fresh, with a local shell or with the tab it was opened for.
 */

/** A session to open in a new window: Copy to New Window, or a copy dropped on another window. */
export interface CopiedSession {
  kind: 'local' | 'ssh';
  target: string | null;
  title: string;
  color: string | null;
}

/** A live session handed over (Move to New Window, a tab dragged out): it is attached, not
 *  opened again, and its screen and scrollback come with it. */
export interface MovedSession {
  kind: 'move';
  session: CopiedSession;
  sessionId: number;
  /** The screen and scrollback, serialised by the window it leaves. */
  screen: string;
  logPath: string | null;
  logError: string | null;
  user: string;
  /** A debug connection (SKEIN-17): its level and file, so its panel goes along. */
  debug?: number;
  debugPath?: string | null;
  /** The jump hosts on the way (SKEIN-26). */
  route?: string[];
}

export type Adopt = { kind: 'copy'; session: CopiedSession } | MovedSession;

export interface WindowInit {
  fresh?: boolean;
  adopt?: Adopt | null;
  /** Check for Updates… chosen with no terminal window open: run it once loaded (SKEIN-57). */
  check_updates?: boolean;
}

declare global {
  interface Window {
    __SKEIN_INIT__?: WindowInit;
  }
}

/** What this window's page starts with (the backend's initialisation script). */
export function windowInit(): WindowInit {
  try {
    return window.__SKEIN_INIT__ ?? {};
  } catch {
    return {};
  }
}

/** This window's label; `main` outside Tauri. */
export function windowLabel(): string {
  try {
    const meta = (window as unknown as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } }).__TAURI_INTERNALS__;
    return meta?.metadata?.currentWindow?.label ?? 'main';
  } catch {
    return 'main';
  }
}

/** The storage key of this window's workspace: the first window keeps the old key. */
export function workspaceKey(base: string, label: string = windowLabel()): string {
  return label === 'main' ? base : `${base}:${label}`;
}

/** Whether `a` is a session to open (it comes from another window's page). */
export function isAdopt(a: unknown): a is Adopt {
  if (!a || typeof a !== 'object') return false;
  const x = a as Adopt;
  if ((x.kind !== 'copy' && x.kind !== 'move') || !x.session || typeof x.session.title !== 'string') return false;
  if (x.kind === 'move' && (typeof x.sessionId !== 'number' || typeof x.screen !== 'string')) return false;
  const s = x.session;
  if (s.kind === 'local') return true;
  return s.kind === 'ssh' && typeof s.target === 'string' && !!s.target && !/\s/.test(s.target) && !s.target.startsWith('-');
}
