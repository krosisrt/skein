/**
 * The log browser (DESIGN §10, SKEIN-53; owner, 2026-12-17) and its replay: the pure parts,
 * tested in logs.test.ts. What the Logs panel lists (a host's sessions by day, how long each
 * ran, how it ended) and how a recording plays (parts joined, pauses shortened, what is due).
 */

/** A host's folder in the logs folder (`logs_hosts`). */
export interface HostLogs {
  host: string;
  sessions: number;
  bytes: number;
  latest: number;
}

/** One session's files (`logs_sessions`, `src/logging/browse.rs`). Times are ms since the epoch. */
export interface LogSession {
  host: string;
  stem: string;
  tab: string;
  started: number;
  ended: number | null;
  how: string | null;
  lastWrite: number;
  userHost: string | null;
  bytes: number;
  parts: number;
  hasText: boolean;
  hasCast: boolean;
  hasDebug: boolean;
  open: boolean;
}

/** The folder a tab's log is in: its host's, as the files were named. */
export function hostFolder(logPath: string | null): string | null {
  if (!logPath) return null;
  const parts = logPath.split(/[\\/]/);
  return parts.length >= 2 ? parts[parts.length - 2] || null : null;
}

/** How long it ran: to its closing line, or now while open, or its last write when it stopped
 *  without one (the app was killed). */
export function ranMs(s: LogSession, now: number): number {
  const end = s.ended ?? (s.open ? now : s.lastWrite);
  return Math.max(0, end - s.started);
}

/** "45 s", "12 min", "1 h 4 min", "2 d 3 h". */
export function durationText(ms: number): string {
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 24) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d} d ${h % 24} h` : `${d} d`;
}

const two = (n: number) => String(n).padStart(2, '0');

/** "22:10". */
export function clock(ms: number): string {
  const d = new Date(ms);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
}

/** "Today", "Yesterday", "Mon 15 Dec", "Mon 15 Dec 2025" before this year; local time. */
export function dayLabel(ms: number, now: number): string {
  const d = new Date(ms);
  const today = new Date(now);
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((start(today) - start(d)) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  const label = `${d.toLocaleString('en-GB', { weekday: 'short' })} ${d.getDate()} ${d.toLocaleString('en-GB', { month: 'short' })}`;
  return d.getFullYear() === today.getFullYear() ? label : `${label} ${d.getFullYear()}`;
}

/** The sessions (newest first) under their day, in order. */
export function byDay(sessions: readonly LogSession[], now: number): { day: string; sessions: LogSession[] }[] {
  const out: { day: string; sessions: LogSession[] }[] = [];
  for (const s of sessions) {
    const day = dayLabel(s.started, now);
    const last = out[out.length - 1];
    if (last && last.day === day) last.sessions.push(s);
    else out.push({ day, sessions: [s] });
  }
  return out;
}

/** How it ended, in words, for a row's tooltip. */
export function endText(s: LogSession): string {
  if (s.open) return 'Still open';
  if (s.how === null) return 'Stopped without a closing line (Skein was not quit normally)';
  if (s.how === 'app quit') return 'Ended when Skein quit';
  if (s.how === 'exit 0') return 'Ended normally';
  return `Ended: ${s.how}`;
}

// ----- Replay -----

/** One event of a recording (asciicast v2, `src/logging/cast.rs`): output or a resize, never
 *  input. `t`: seconds from the session's start. */
export interface CastEvent {
  t: number;
  kind: 'o' | 'r';
  data: string;
}

export interface Recording {
  cols: number;
  rows: number;
  events: CastEvent[];
  /** Seconds, to the last event. */
  duration: number;
}

/** A session's recording parts as one: the size from the first part's header; a later part
 *  starts when the one before reached its size limit, so its times continue from that part's
 *  last event. Lines that are not events (a header, a line cut short by a crash) are skipped. */
export function parseCast(parts: readonly string[]): Recording {
  let cols = 80;
  let rows = 24;
  const events: CastEvent[] = [];
  let offset = 0;
  parts.forEach((text, i) => {
    let last = 0;
    for (const line of text.split('\n')) {
      if (!line.trim()) continue;
      let v: unknown;
      try {
        v = JSON.parse(line);
      } catch {
        continue;
      }
      if (v && typeof v === 'object' && !Array.isArray(v)) {
        const h = v as { width?: unknown; height?: unknown };
        if (i === 0 && typeof h.width === 'number' && typeof h.height === 'number' && h.width > 0 && h.height > 0) {
          cols = h.width;
          rows = h.height;
        }
        continue;
      }
      if (!Array.isArray(v) || v.length < 3) continue;
      const [t, kind, data] = v as [unknown, unknown, unknown];
      if (typeof t !== 'number' || !Number.isFinite(t) || typeof data !== 'string' || (kind !== 'o' && kind !== 'r')) continue;
      last = Math.max(last, t);
      // Never backwards: a stamp out of order plays with the one before.
      const at = Math.max(offset + t, events.length ? events[events.length - 1].t : 0);
      events.push({ t: at, kind, data });
    }
    offset += last;
  });
  return { cols, rows, events, duration: events.length ? events[events.length - 1].t : 0 };
}

/** A resize event's size, `"100x28"`. */
export function resizeOf(data: string): { cols: number; rows: number } | null {
  const m = /^(\d+)x(\d+)$/.exec(data.trim());
  if (!m) return null;
  const cols = Number(m[1]);
  const rows = Number(m[2]);
  return cols > 0 && rows > 0 && cols <= 1000 && rows <= 1000 ? { cols, rows } : null;
}

/** When each event plays, in seconds: as recorded, or with every pause longer than `maxIdle`
 *  shortened to it ("Skip pauses"). */
export function playTimes(events: readonly CastEvent[], maxIdle: number | null): number[] {
  const out: number[] = [];
  let prev = 0;
  let at = 0;
  for (const e of events) {
    const gap = Math.max(0, e.t - prev);
    at += maxIdle === null ? gap : Math.min(gap, maxIdle);
    out.push(at);
    prev = e.t;
  }
  return out;
}

/** How many events are due by play time `t`: those at or before it (`times` ascending). */
export function dueCount(times: readonly number[], t: number): number {
  let lo = 0;
  let hi = times.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (times[mid] <= t) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** "1:05" or "1:02:05". */
export function playClock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`;
}
