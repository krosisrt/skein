// A local tab's folder and the paths in its output (SKEIN-61, DESIGN §11): the pure parts. What a
// text names is decided by the core (`skein::localpath`), which looks at the disk.

/** As the `local_paths` command answers. */
export interface LocalPaths {
  cwd: string | null;
  home: string | null;
  path: string | null;
  mayOpen: boolean;
}

interface Row {
  isWrapped: boolean;
  translateToString(trimRight?: boolean, startColumn?: number, endColumn?: number): string;
}

/** The whole line of output at a cell (wrapped rows joined) and the character there. Characters,
 *  not cells: a wide one takes two cells. */
export function lineAt(rows: { getLine(y: number): Row | undefined }, y: number, x: number): { text: string; col: number } | null {
  let top = y;
  while (top > 0 && rows.getLine(top)?.isWrapped) top--;
  let text = '';
  let col = 0;
  for (let i = top; i === top || rows.getLine(i)?.isWrapped; i++) {
    const row = rows.getLine(i);
    if (!row) return null;
    if (i === y) col = [...(text + row.translateToString(false, 0, x))].length;
    text += row.translateToString(!rows.getLine(i + 1)?.isWrapped);
  }
  return col < [...text].length ? { text, col } : null;
}

/** A path under the home with `~`. */
export function underHome(path: string, home: string | null): string {
  if (!home || home === '/') return path;
  if (path === home) return '~';
  return path.startsWith(`${home}/`) ? `~${path.slice(home.length)}` : path;
}

/** A path short enough for a menu: its end, which tells files apart. */
export function menuPath(path: string, max = 48): string {
  const chars = [...path];
  return chars.length <= max ? path : `…${chars.slice(-(max - 1)).join('')}`;
}
