/**
 * Tunnels (SKEIN-23, docs/tunnels/PLAN.md): the saved tunnels and where each stands, kept
 * current in every window (`tunnels-changed` from the backend; `hosts-changed` after a hand
 * edit of tunnels.toml). The connections themselves are the backend's (src-tauri tunnels.rs),
 * and so are the new tries of a keep-up tunnel (SKEIN-29, docs/next/tunnels-next.md).
 */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type TunnelKind = 'local' | 'remote' | 'socks';

export interface TunnelData {
  host: string;
  name: string;
  local?: string;
  remote?: string;
  socks?: string;
  to?: string;
  /** Started when Skein starts (absent: no). */
  at_start?: boolean;
  /** A dropped connection is made again (absent: no). */
  keep_up?: boolean;
}

export interface TunnelInfo extends TunnelData {
  describe: string;
  state: 'stopped' | 'starting' | 'running' | 'reconnecting' | 'failed';
  /** Failed: why. Reconnecting: why the last try failed. */
  error?: string;
  /** Reconnecting: the next try's number, and when it starts (ms since 1970). */
  attempt?: number;
  at?: number;
}

/** Someone wants it up: starting, running, or waiting for a new try. Its menu says Stop. */
export function isOn(t: TunnelInfo): boolean {
  return t.state === 'running' || t.state === 'starting' || t.state === 'reconnecting';
}

/** "reconnecting in 10 s (try 3)", for a keep-up tunnel waiting for its next try. */
export function waitWords(t: TunnelInfo, now: number): string {
  const s = Math.max(0, Math.ceil(((t.at ?? now) - now) / 1000));
  return `reconnecting ${s > 0 ? `in ${s} s` : 'now'} (try ${t.attempt ?? 1})`;
}

export function kindOf(t: TunnelData): TunnelKind {
  return t.remote !== undefined ? 'remote' : t.socks !== undefined ? 'socks' : 'local';
}

/** The port a tunnel opens, whichever kind it is. */
export function portOf(t: TunnelData): string {
  return t.local ?? t.remote ?? t.socks ?? '';
}

/** What to connect to on this computer (local and SOCKS), for Copy Address. */
export function addressOf(t: TunnelData): string | null {
  const p = t.local ?? t.socks;
  if (p === undefined) return null;
  return p.includes(':') ? p : `localhost:${p}`;
}

/** A tunnel as the editor holds it, and back. */
export interface TunnelDraft {
  host: string;
  name: string;
  kind: TunnelKind;
  port: string;
  to: string;
  atStart: boolean;
  keepUp: boolean;
}

export function toDraft(t: TunnelData): TunnelDraft {
  return { host: t.host, name: t.name, kind: kindOf(t), port: portOf(t), to: t.to ?? '', atStart: !!t.at_start, keepUp: !!t.keep_up };
}

/** A new tunnel's draft. */
export function newDraft(host = ''): TunnelDraft {
  return { host, name: '', kind: 'local', port: '', to: 'localhost:', atStart: false, keepUp: false };
}

export function fromDraft(d: TunnelDraft): TunnelData {
  const t: TunnelData = { host: d.host.trim(), name: d.name.trim() };
  t[d.kind] = d.port.trim();
  if (d.kind !== 'socks') t.to = d.to.trim();
  // Left out when off, as the file leaves them out.
  if (d.atStart) t.at_start = true;
  if (d.keepUp) t.keep_up = true;
  return t;
}

/** Quick hints before Save; the backend's check is the one that counts. */
export function draftProblem(d: TunnelDraft): string | null {
  if (!d.host.trim() || /\s/.test(d.host.trim()) || d.host.trim().startsWith('-')) return 'Which host does it go through?';
  if (!d.name.trim()) return 'A tunnel needs a name.';
  const port = d.port.trim().replace(/^.*:/, '');
  if (!/^\d+$/.test(port) || Number(port) < 1 || Number(port) > 65535) return 'The port is a number from 1 to 65535 (or address:port).';
  if (d.kind !== 'socks' && !/^(\[[^\]]+\]|[^:\s]+):\d+$/.test(d.to.trim())) return 'Where does it lead? host:port';
  return null;
}

class TunnelStore {
  list = $state<TunnelInfo[]>([]);
  /** tunnels.toml does not read. */
  problem = $state<string | null>(null);
  /** Hosts with a tunnel running, for the host list's mark. */
  runningHosts = $derived(new Set(this.list.filter((t) => t.state === 'running').map((t) => t.host)));

  async load() {
    try {
      const v = await invoke<{ tunnels: TunnelInfo[]; problem: string | null }>('tunnels_list');
      this.list = v.tunnels;
      this.problem = v.problem;
    } catch (e) {
      this.problem = String(e);
    }
  }

  /** Reads now and on every change; returns the unlisten. */
  async watch(): Promise<() => void> {
    void this.load();
    const a = await listen('tunnels-changed', () => void this.load());
    const b = await listen('hosts-changed', () => void this.load());
    return () => {
      a();
      b();
    };
  }

  /** The at-start tunnels, once this window listens for login prompts (the backend starts them
   *  once per run of Skein, for the first window that asks). */
  launch() {
    return invoke('tunnels_launch').catch(() => {
      /* outside Tauri */
    });
  }

  start(t: TunnelData) {
    return invoke('tunnel_start', { host: t.host, name: t.name });
  }

  stop(t: TunnelData) {
    return invoke('tunnel_stop', { host: t.host, name: t.name });
  }

  save(tunnel: TunnelData, old: TunnelData | null) {
    return invoke('tunnel_save', { tunnel, old: old ? [old.host, old.name] : null });
  }

  remove(t: TunnelData) {
    return invoke('tunnel_delete', { host: t.host, name: t.name });
  }
}

export const tunnels = new TunnelStore();
