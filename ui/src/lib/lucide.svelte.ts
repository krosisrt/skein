/**
 * Lucide icons by name for the host list (owner, 2026-11-20): `server`, `hard-drive`,
 * `database`… as on lucide.dev. Any name can be chosen, so the whole set ships, but in its own
 * chunk, loaded the first time an icon is needed (Mac check of fe98c1c: it took the main
 * bundle from 125 kB to 928 kB). Drawn from lucide's element lists, no DOM code of theirs.
 */

export type IconNode = [tag: string, attrs: Record<string, string | number>][];

/** `hard-drive` → `HardDrive`. */
export function pascal(name: string): string {
  return name
    .trim()
    .split(/[-_\s]+/)
    .filter(Boolean)
    .map((w) => w[0].toUpperCase() + w.slice(1).toLowerCase())
    .join('');
}

/** `HardDrive` → `hard-drive`, `Gamepad2` → `gamepad-2` (as lucide.dev writes them). */
export function kebab(name: string): string {
  return name
    .replace(/([a-z])([A-Z0-9])/g, '$1-$2')
    .replace(/([0-9])([A-Z])/g, '$1-$2')
    .replace(/([A-Z])(?=[A-Z])/g, '$1-')
    .toLowerCase();
}

/** The loaded set; null until `loadIcons()` resolves (components redraw then). */
export const iconSet = $state<{ icons: Record<string, IconNode> | null }>({ icons: null });
let loading: Promise<void> | null = null;

/** Loads the set once; later calls share the first. */
export function loadIcons(): Promise<void> {
  loading ??= import('lucide').then((m) => {
    iconSet.icons = m.icons as unknown as Record<string, IconNode>;
  });
  return loading;
}

/** The icon's elements, or null for an unknown name (or before the set has loaded). */
export function iconNode(name: string | null | undefined): IconNode | null {
  if (!name) return null;
  if (!iconSet.icons) {
    void loadIcons();
    return null;
  }
  return iconSet.icons[pascal(name)] ?? null;
}

let names: string[] | null = null;

/** Every icon name, in kebab case (empty before the set has loaded). */
export function iconNames(): string[] {
  if (!iconSet.icons) {
    void loadIcons();
    return [];
  }
  names ??= Object.keys(iconSet.icons).map(kebab).sort();
  return names;
}

/** Names containing the query, shortest first (the best match), at most `limit`. */
export function searchIcons(query: string, limit = 48): string[] {
  const q = query.trim().toLowerCase().replace(/\s+/g, '-');
  if (!q) return [];
  return iconNames()
    .filter((n) => n.includes(q))
    .sort((a, b) => (a.startsWith(q) ? 0 : 1) - (b.startsWith(q) ? 0 : 1) || a.length - b.length || a.localeCompare(b))
    .slice(0, limit);
}
