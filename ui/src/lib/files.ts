/**
 * The Files panel's helpers (SKEIN-24, docs/sftp/PLAN.md): remote POSIX paths, sizes in words,
 * the shell's directory from OSC 7. The files themselves are the backend's (src-tauri files.rs).
 */

export interface Entry {
  name: string;
  dir: boolean;
  link: boolean;
  size: number;
  /** Seconds since 1970. */
  modified: number | null;
  mode: number | null;
}

export interface Transfer {
  id: number;
  host: string;
  name: string;
  up: boolean;
  done: number;
  total: number;
  state: 'running' | 'done' | 'failed' | 'stopped';
  error: string | null;
  path: string | null;
}

export function join(dir: string, name: string): string {
  return dir.endsWith('/') ? `${dir}${name}` : `${dir}/${name}`;
}

export function parent(path: string): string {
  const p = path.replace(/\/+$/, '');
  const i = p.lastIndexOf('/');
  return i <= 0 ? '/' : p.slice(0, i);
}

/** The path bar's parts: `/`, then each folder, each with the path it opens. */
export function crumbs(path: string): { name: string; path: string }[] {
  const out = [{ name: '/', path: '/' }];
  let at = '';
  for (const part of path.split('/').filter(Boolean)) {
    at += `/${part}`;
    out.push({ name: part, path: at });
  }
  return out;
}

export function humanSize(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]}`;
}

/** "13 Dec 15:40" this year, "13 Dec 2025" before. */
export function shortDate(seconds: number | null, now = new Date()): string {
  if (seconds === null) return '';
  const d = new Date(seconds * 1000);
  const day = `${d.getDate()} ${d.toLocaleString('en-GB', { month: 'short' })}`;
  if (d.getFullYear() !== now.getFullYear()) return `${day} ${d.getFullYear()}`;
  return `${day} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** OSC 7's `file://host/path` (the shell's current directory) as a path; null otherwise. */
export function osc7Path(data: string): string | null {
  const m = /^file:\/\/[^/]*(\/.*)$/.exec(data.trim());
  if (!m?.[1]) return null;
  try {
    return decodeURIComponent(m[1]);
  } catch {
    return null;
  }
}

/**
 * The shell's directory from the terminal title (SKEIN-37), for shells that send no OSC 7: stock
 * bash on Debian and Ubuntu sets the title to `user@host: \w` at each prompt (~/.bashrc, for xterm
 * terminals), and RHEL's /etc/bashrc to `user@host:~/dir`; a `(chroot)` may lead. Gives the path as
 * the title has it (`~` or `~/…` kept, for `expandHome`), or null for any other title (a program's,
 * vim's, a path shortened by PROMPT_DIRTRIM).
 */
export function titleCwd(title: string): string | null {
  const m = /^(?:\([^)]*\))?[^@\s:()]+@[^\s:]+:\s?(~|~\/.*|\/.*)$/.exec(title.trim());
  if (!m?.[1]) return null;
  const p = m[1];
  if (p.includes('/.../')) return null;
  return p;
}

/** `~` and `~/…` under `home`; other paths as they are; null while a `~` has no home to go under. */
export function expandHome(path: string | null | undefined, home: string | null | undefined): string | null {
  if (!path) return null;
  if (path !== '~' && !path.startsWith('~/')) return path;
  if (!home) return null;
  return path === '~' ? home : join(home, path.slice(2));
}

/** A path for the shell: in single quotes, a quote inside written as '\'' . */
export function shellQuote(path: string): string {
  return `'${path.replace(/'/g, "'\\''")}'`;
}

/** The names among `paths` (local, dropped or picked) that the folder shown has already. */
export function conflicts(paths: readonly string[], listing: readonly Entry[]): string[] {
  const names = new Set(listing.map((e) => e.name));
  return paths.map((p) => p.replace(/\/+$/, '').split('/').pop() ?? p).filter((n) => names.has(n));
}

/**
 * A click on `name` in the list `names`: one alone, a run from the anchor (Shift), or one more or
 * less (⌘, Ctrl on Linux: `multi`); Shift with ⌘ adds the run to what is picked.
 */
export function nextSelection(
  names: readonly string[],
  picked: readonly string[],
  anchor: string | null,
  name: string,
  shift: boolean,
  multi: boolean,
): { picked: string[]; anchor: string | null } {
  if (shift && anchor && names.includes(anchor) && names.includes(name)) {
    const a = names.indexOf(anchor);
    const b = names.indexOf(name);
    const run = names.slice(Math.min(a, b), Math.max(a, b) + 1);
    return { picked: multi ? [...new Set([...picked, ...run])] : run, anchor };
  }
  if (multi) return { picked: picked.includes(name) ? picked.filter((n) => n !== name) : [...picked, name], anchor: name };
  return { picked: [name], anchor: name };
}

/** Hidden files (a leading dot) left out unless asked for. */
export function visible(entries: readonly Entry[], hidden: boolean): Entry[] {
  return hidden ? [...entries] : entries.filter((e) => !e.name.startsWith('.'));
}
