/** How a session ended, from its exit (DESIGN §3, "End"). */
/** `idle`: restored at start and not connected yet (it connects when first shown). */
export type TabState = 'idle' | 'starting' | 'running' | 'closed' | 'disconnected' | 'failed';

export interface Exit {
  code: number;
  signal: string | null;
}

export function endState(kind: 'local' | 'ssh' | 'files' | 'replay', exit: Exit): TabState {
  if (exit.signal) return kind === 'ssh' ? 'disconnected' : 'closed';
  if (exit.code === 0) return 'closed';
  // ssh exits 255 when the connection fails or drops; other codes are the remote's own.
  if (kind === 'ssh' && exit.code === 255) return 'disconnected';
  return 'failed';
}

/**
 * A hint for failures with a known cause the user can fix. On macOS, until the user allows
 * skein on the local network (System Settings › Privacy & Security › Local Network), connects
 * from skein and its children to LAN addresses fail at once with "No route to host".
 */
export function failureHint(kind: 'local' | 'ssh' | 'files' | 'replay', exit: Exit, tail: string, os: 'mac' | 'linux', route: readonly string[] = []): string | null {
  // A jump host that did not answer (SKEIN-26): ssh names it, and it is on the tab's route.
  if (kind === 'ssh' && exit.code === 255 && route.length) {
    const m = /ssh: connect to host (\S+) port \d+: ([^\r\n]+)/i.exec(tail);
    if (m?.[1] && route.includes(m[1])) return `The jump host ${m[1]} did not answer (${m[2]?.trim()}).`;
    if (/Connection closed by UNKNOWN port 65535/i.test(tail)) return `A jump host on the way (${route.join(' → ')}) closed the connection.`;
  }
  if (os === 'mac' && kind === 'ssh' && exit.code === 255 && /No route to host/i.test(tail)) {
    return 'macOS may be blocking Skein from the local network: System Settings › Privacy & Security › Local Network › Skein.';
  }
  return null;
}

/** Seconds before automatic reconnect attempt `n` (0-based): quick first, then every 30 s. */
export const RECONNECT_DELAYS = [1, 2, 5, 10, 30];
export const RECONNECT_MAX = 10;

export function reconnectDelay(attempt: number): number {
  return RECONNECT_DELAYS[Math.min(attempt, RECONNECT_DELAYS.length - 1)];
}

/**
 * Whether a session that just ended reconnects on its own (`reconnect = "auto"`, DESIGN §6):
 * an ssh connection that dropped (not one the user or remote closed), after it had run a while
 * (`ranMs`), or while retrying. A login that fails at once does not loop.
 */
export function autoReconnect(kind: 'local' | 'ssh' | 'files' | 'replay', state: TabState, mode: unknown, ranMs: number, attempt: number): boolean {
  if (kind !== 'ssh' || mode !== 'auto' || state !== 'disconnected') return false;
  if (attempt >= RECONNECT_MAX) return false;
  return attempt > 0 || ranMs >= 3000;
}

export function endMessage(state: TabState, exit: Exit): string {
  const how = exit.signal ? `signal ${exit.signal}` : `exit ${exit.code}`;
  switch (state) {
    case 'disconnected':
      return `Disconnected (${how})`;
    case 'failed':
      return `Ended with an error (${how})`;
    default:
      return `Session closed (${how})`;
  }
}
