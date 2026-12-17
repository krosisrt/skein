import { describe, expect, it, vi } from 'vitest';
import { addFoldPart, allEntries, foldEntries, withAll, type MenuItem } from './sidebarFold';

const item = (items: MenuItem[], label: string) => items.find((i) => i.label === label)!;

describe('sidebar folding (SKEIN-36)', () => {
  it('greys Expand or Collapse when it would change nothing', () => {
    const expand = vi.fn();
    const collapse = vi.fn();
    const items = foldEntries({ expand: false, collapse: true }, expand, collapse);
    expect(item(items, 'Expand').disabled).toBe(true);
    expect(item(items, 'Collapse').disabled).toBe(false);
    item(items, 'Collapse').run();
    expect(collapse).toHaveBeenCalledOnce();
    expect(expand).not.toHaveBeenCalled();
  });

  it('ends every menu with Expand All and Collapse All, for every part of the sidebar', () => {
    const groups = { canExpand: () => true, canCollapse: () => false, expandAll: vi.fn(), collapseAll: vi.fn() };
    const pinned = { canExpand: () => false, canCollapse: () => false, expandAll: vi.fn(), collapseAll: vi.fn() };
    const offGroups = addFoldPart('groups', groups);
    const offPinned = addFoldPart('pinned', pinned);
    try {
      const menu = withAll([{ label: 'Connect', run: () => {} }]);
      expect(menu.map((i) => i.label)).toEqual(['Connect', 'Expand All', 'Collapse All']);
      // A line above the sidebar's entries.
      expect(item(menu, 'Expand All').rule).toBe(true);
      expect(item(menu, 'Expand All').disabled).toBe(false);
      // Nothing open anywhere: Collapse All is greyed.
      expect(item(menu, 'Collapse All').disabled).toBe(true);
      item(menu, 'Expand All').run();
      expect(groups.expandAll).toHaveBeenCalledOnce();
      expect(pinned.expandAll).toHaveBeenCalledOnce();
      // The space under the list: the sidebar's entries alone, no line on top.
      const alone = withAll([]);
      expect(alone.map((i) => i.label)).toEqual(['Expand All', 'Collapse All']);
      expect(alone[0].rule).toBeFalsy();
    } finally {
      offGroups();
      offPinned();
    }
    // Parts that went away are no longer asked.
    expect(allEntries().every((i) => i.disabled)).toBe(true);
  });

  it('keeps a part added again under the same name when the old one goes', () => {
    const a = { canExpand: () => true, canCollapse: () => true, expandAll: vi.fn(), collapseAll: vi.fn() };
    const b = { ...a, expandAll: vi.fn() };
    const offA = addFoldPart('groups', a);
    const offB = addFoldPart('groups', b);
    offA();
    item(allEntries(), 'Expand All').run();
    expect(b.expandAll).toHaveBeenCalledOnce();
    expect(a.expandAll).not.toHaveBeenCalled();
    offB();
  });
});
