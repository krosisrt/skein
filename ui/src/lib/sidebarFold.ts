/**
 * Folding the sidebar from its right-click menu (SKEIN-36; theme-kit STYLE.md "Sidebar", owner
 * 2026-12-13, as Kairo's OCU-47 `sidebarFold.ts`). Every menu in the sidebar's content ends with
 * "Expand All" and "Collapse All", for the whole sidebar; a heading that folds (a group, the
 * Pinned and Tunnels sections) starts its own with "Expand" and "Collapse". "Collapse All" shuts
 * the groups; the sections stay as they are (they hold no folders). An entry that would change
 * nothing is greyed.
 *
 * Each part of the sidebar (the groups, Pinned, Tunnels) says here what it can do, while it is
 * mounted.
 */

/** An entry of a menu (PaneMenu's). */
export interface MenuItem {
  label: string;
  hint?: string;
  disabled?: boolean;
  /** A line above it. */
  rule?: boolean;
  run: () => void;
}

export interface FoldPart {
  /** Something it shows could still open. */
  canExpand(): boolean;
  /** Something "Collapse All" closes is open. */
  canCollapse(): boolean;
  expandAll(): void;
  collapseAll(): void;
}

const parts = new Map<string, FoldPart>();

/** Adds a part of the sidebar; the function returned takes it away again. */
export function addFoldPart(name: string, part: FoldPart): () => void {
  parts.set(name, part);
  return () => {
    if (parts.get(name) === part) parts.delete(name);
  };
}

/** "Expand All" and "Collapse All", for every part of the sidebar. */
export function allEntries(): MenuItem[] {
  const list = [...parts.values()];
  return [
    { label: 'Expand All', disabled: !list.some((p) => p.canExpand()), run: () => list.forEach((p) => p.expandAll()) },
    { label: 'Collapse All', disabled: !list.some((p) => p.canCollapse()), run: () => list.forEach((p) => p.collapseAll()) },
  ];
}

/** A sidebar menu: its own entries, then the whole sidebar's after a line (alone, without one). */
export function withAll(items: MenuItem[]): MenuItem[] {
  const all = allEntries();
  if (items.length) all[0] = { ...all[0], rule: true };
  return [...items, ...all];
}

/** "Expand" and "Collapse" for one group or section. */
export function foldEntries(can: { expand: boolean; collapse: boolean }, expand: () => void, collapse: () => void): MenuItem[] {
  return [
    { label: 'Expand', disabled: !can.expand, run: expand },
    { label: 'Collapse', disabled: !can.collapse, run: collapse },
  ];
}
