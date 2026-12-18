/**
 * The title bar's middle (SKEIN-44, docs/mockups/TitleBar.html): where you are, what runs there
 * and whether anything else in the window needs you. The pure parts, tested in titleBar.test.ts:
 * the words it shows, the window's counts, and the ladder that trims it when the bar is narrow.
 */

/** `[app] title_bar`: everything (default), the session only, the window's counts only, or the
 *  session's name as before. */
export type TitleMode = 'full' | 'session' | 'window' | 'name';

export function asTitleMode(v: unknown): TitleMode {
  return v === 'session' || v === 'window' || v === 'name' ? v : 'full';
}

// ----- Words -----

/** Where a prompt ends: `$ `, `# `, `% `, `> `, `❯ `, as most do (notices' DEFAULT_PROMPT). */
const PROMPT_END = /[$#%>❯]\s/;

/** The command without the prompt before it: the watch keeps the line as the screen showed it at
 *  Enter. `prompt` is the host's own (`prompt` in hosts.toml), matched up to its end. */
export function commandText(line: string, prompt: RegExp | null = null): string {
  const text = line.trim();
  if (prompt) {
    // The pattern is anchored at the line's end (the prompt alone); here the command follows it.
    const src = prompt.source.endsWith('$') && !prompt.source.endsWith('\\$') ? prompt.source.slice(0, -1) : prompt.source;
    let m: RegExpExecArray | null = null;
    try {
      m = new RegExp(src, prompt.flags.replace('g', '')).exec(text);
    } catch {
      m = null;
    }
    if (m && m[0] && m.index + m[0].length < text.length) return text.slice(m.index + m[0].length).trim();
  }
  const m = PROMPT_END.exec(text);
  return m ? text.slice(m.index + m[0].length).trim() : text;
}

/** user and host of an ssh target (`alias`, `user@host`, `user@host:port`, `[v6]:port`); the user
 *  the session logged in as when the target names none. */
export function whoOf(target: string, sessionUser = ''): { user: string; host: string } {
  const at = target.lastIndexOf('@');
  const user = at >= 0 ? target.slice(0, at) : sessionUser;
  let host = at >= 0 ? target.slice(at + 1) : target;
  const v6 = /^\[([^\]]+)\](?::\d+)?$/.exec(host);
  host = v6 ? v6[1] : host.replace(/:\d+$/, '');
  return { user, host };
}

/** The ssh command that opens the same session, for Copy. */
export function sshCommand(target: string): string {
  const port = /^(.*?)(?::(\d+))$/.exec(target);
  if (port && !port[1].endsWith(']') && port[1].includes(':')) return `ssh ${target}`; // a bare IPv6
  if (port) return `ssh -p ${port[2]} ${port[1].replace(/^(.*@)?\[(.*)\]$/, '$1$2')}`;
  return `ssh ${target}`;
}

/** The home folder as ~: /home/<user>, /Users/<user>, /root for root. */
export function tildePath(path: string, user: string): string {
  const homes = user ? [`/home/${user}`, `/Users/${user}`, ...(user === 'root' ? ['/root'] : [])] : [];
  for (const h of homes) {
    if (path === h) return '~';
    if (path.startsWith(h + '/')) return '~' + path.slice(h.length);
  }
  return path;
}

/** A folder three ways, from long to short: whole, its first and last names, its last name. */
export function pathForms(path: string): [string, string, string] {
  const abs = path.startsWith('/');
  const names = path.split('/').filter(Boolean);
  const last = names.length ? names[names.length - 1] : path || '/';
  if (names.length <= 2) return [path, path, last];
  const first = abs ? `/${names[0]}` : names[0];
  return [path, `${first}/…/${last}`, last];
}

/** How long, short and steady (the bar redraws it each second): 12s, 3m 12s, 12m, 1h 4m. */
export function elapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 10) return `${m}m ${s % 60}s`;
  if (m < 60) return `${m}m`;
  return `${Math.floor(m / 60)}h ${m % 60}m`;
}

/** Black or white, whichever reads on `colour` (`#rgb` or `#rrggbb`); white for anything else. */
export function readableOn(colour: string | null): string {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(colour ?? '');
  if (!m) return '#ffffff';
  const hex = m[1].length === 3 ? [...m[1]].map((c) => c + c).join('') : m[1];
  const lin = (i: number) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  const l = 0.2126 * lin(0) + 0.7152 * lin(2) + 0.0722 * lin(4);
  // Contrast with black (l + 0.05) / 0.05 against white 1.05 / (l + 0.05): equal at l ≈ 0.179.
  return l > 0.179 ? '#000000' : '#ffffff';
}

/** What a click on the title bar opens: a menu for the session, its command, or one of the
 *  window's counts. */
export type BarMenu = 'host' | 'command' | 'sessions' | 'down' | 'notices' | 'tunnels' | 'update' | 'problems';

// ----- The window's counts -----

export interface TabLike {
  key: number;
  /** A Files tab (SKEIN-41) is not a session: no terminal. */
  kind?: string;
  state: string;
  notice?: unknown;
}

export interface TunnelLike {
  state: 'stopped' | 'starting' | 'running' | 'reconnecting' | 'failed';
}

export interface Counts<T extends TabLike, U extends TunnelLike> {
  sessions: number;
  /** Dropped or failed to connect: they want a reconnect. */
  down: T[];
  /** A notice not seen yet (SKEIN-27). */
  notices: T[];
  /** Tunnels someone wants up (stopped ones are the user's choice): how many, how many are up,
   *  and the ones that are not. */
  tunnels: { wanted: number; up: number; problems: U[] };
  /** Something needs you. */
  problems: number;
}

export function counts<T extends TabLike, U extends TunnelLike>(tabs: T[], tunnels: U[]): Counts<T, U> {
  const down = tabs.filter((t) => t.state === 'disconnected' || t.state === 'failed');
  const notices = tabs.filter((t) => !!t.notice);
  const wanted = tunnels.filter((t) => t.state !== 'stopped');
  const problems = wanted.filter((t) => t.state === 'reconnecting' || t.state === 'failed');
  return {
    sessions: tabs.filter((t) => t.kind !== 'files' && t.kind !== 'replay').length,
    down,
    notices,
    tunnels: { wanted: wanted.length, up: wanted.filter((t) => t.state === 'running').length, problems },
    problems: down.length + notices.length + problems.length,
  };
}

// ----- Trimming (owner, 2026-12-15: "condense, reduce, trim when needed") -----

/**
 * What the bar shows at one step of the ladder. The left side: the warn label, user@host, the
 * folder, the running command. The right side: the chips (labels, icons with numbers, or one
 * merged chip). The host's name is never dropped: past the last step it ends in an ellipsis.
 */
export interface Layout {
  pill: boolean;
  user: boolean;
  path: 'full' | 'middle' | 'last' | 'none';
  cmd: 'full' | 'time' | 'none';
  chips: 'full' | 'compact' | 'merged';
}

/** Least useful first: the folder's middle, the command's words, the chips' words, the folder
 *  down to its name, the user, the folder, the command, the chips into one, the warn label (the
 *  colour stays). */
export const LADDER: readonly Layout[] = [
  { pill: true, user: true, path: 'full', cmd: 'full', chips: 'full' },
  { pill: true, user: true, path: 'middle', cmd: 'full', chips: 'full' },
  { pill: true, user: true, path: 'middle', cmd: 'time', chips: 'full' },
  { pill: true, user: true, path: 'middle', cmd: 'time', chips: 'compact' },
  { pill: true, user: true, path: 'last', cmd: 'time', chips: 'compact' },
  { pill: true, user: false, path: 'last', cmd: 'time', chips: 'compact' },
  { pill: true, user: false, path: 'none', cmd: 'time', chips: 'compact' },
  { pill: true, user: false, path: 'none', cmd: 'none', chips: 'compact' },
  { pill: true, user: false, path: 'none', cmd: 'none', chips: 'merged' },
  { pill: false, user: false, path: 'none', cmd: 'none', chips: 'merged' },
];

/** The width of each piece as drawn (measured off screen), 0 for a piece that is not there. */
export interface Widths {
  pill: number;
  /** The mark, the light and the host. */
  host: number;
  /** `user@` before the host. */
  user: number;
  path: { full: number; middle: number; last: number };
  cmd: { full: number; time: number };
  chips: { full: number; compact: number; merged: number };
  /** Between two pieces on one side. */
  gap: number;
  /** At least this between the two sides. */
  between: number;
}

/** The width a layout needs. */
export function need(l: Layout, w: Widths): number {
  const left = [w.pill * +l.pill, w.host + (l.user ? w.user : 0), l.path === 'none' ? 0 : w.path[l.path], l.cmd === 'none' ? 0 : w.cmd[l.cmd]].filter(
    (x) => x > 0,
  );
  const right = w.chips[l.chips];
  const leftW = left.reduce((a, b) => a + b, 0) + Math.max(0, left.length - 1) * w.gap;
  return leftW + (right > 0 && leftW > 0 ? w.between : 0) + right;
}

/**
 * The first step that fits. Going back to a longer step needs `slack` to spare, so a clock that
 * grows a digit or a pixel of rounding cannot make the bar flicker between two steps.
 */
export function pickStep(w: Widths, avail: number, current: number, slack = 12): number {
  for (let i = 0; i < LADDER.length; i++) {
    if (need(LADDER[i], w) + (i < current ? slack : 0) <= avail) return i;
  }
  return LADDER.length - 1;
}
