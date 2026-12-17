import { fuzzy } from './fuzzy';

/** A command the ⌘K palette can run. */
export interface Command {
  id: string;
  label: string;
  hint?: string;
  run: () => void;
  /** A command that opens a session: ⌘Enter puts it beside the focused pane (SKEIN-9). */
  beside?: (side: 'right' | 'down') => void;
}

/**
 * Palette ranking (found on the Mac, f90b895): a host's **name** may match loosely (fuzzy); its
 * address, group and other names only as a plain substring, and below any name match, so a long
 * group name does not pull in every host. A command whose label contains the query, or one of
 * whose words starts with it, ranks with name matches; a scattered command match ranks last.
 */
/** The query is part of the host's name. */
export const TIER_NAME = 3000;
/** The query is part of a command's label. */
export const TIER_COMMAND = 2500;
/** The query's letters are scattered through a host's name (prx → proxmox). */
export const TIER_NAME_LOOSE = 2000;
/** The query is part of a host's address, group or other name. */
export const TIER_OTHER = 1000;
/** Scattered letters in a command's label. */
export const TIER_LOOSE = 0;
/** "Connect to <typed>" comes after every item at or above this (Mac re-check of 6380647). */
export const QUICK_CONNECT_AFTER = TIER_OTHER;

export interface HostFields {
  name: string;
  others: string[];
}

export function hostScore(query: string, h: HostFields): { score: number; positions: number[] } | null {
  const q = query.trim().toLowerCase();
  if (!q) return { score: TIER_NAME, positions: [] };
  const m = fuzzy(q, h.name);
  if (m) {
    const tier = h.name.toLowerCase().includes(q) ? TIER_NAME : TIER_NAME_LOOSE;
    return { score: tier + m.score, positions: m.positions };
  }
  for (const o of h.others) {
    const at = o.toLowerCase().indexOf(q);
    if (at >= 0) return { score: TIER_OTHER + (at === 0 ? 50 : 0) + q.length - o.length * 0.1, positions: [] };
  }
  return null;
}

export function commandScore(query: string, label: string): number | null {
  const q = query.trim().toLowerCase();
  if (!q) return TIER_COMMAND;
  const l = label.toLowerCase();
  if (l.includes(q)) {
    const wordStart = l.split(/[\s:]+/).some((w) => w.startsWith(q));
    return TIER_COMMAND + (wordStart ? 100 : 0) - l.length * 0.1;
  }
  const m = fuzzy(q, label);
  return m ? TIER_LOOSE + m.score : null;
}

/**
 * Quick connect's recents (SKEIN-40): the targets opened last, newest first. With nothing typed,
 * the first `max`; with a query, the typed targets (not hosts: those are found by name) that
 * contain it.
 */
export function recentTargets(recents: readonly { target: string }[], isHost: (t: string) => boolean, query: string, max = 5): string[] {
  const q = query.trim().toLowerCase();
  const seen = new Set<string>();
  const out: string[] = [];
  for (const r of recents) {
    if (seen.has(r.target)) continue;
    seen.add(r.target);
    if (q && (isHost(r.target) || !r.target.toLowerCase().includes(q) || r.target.toLowerCase() === q)) continue;
    out.push(r.target);
    if (out.length >= max) break;
  }
  return out;
}
