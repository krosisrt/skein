/**
 * Debug mode (SKEIN-17, DESIGN §11): the lines of a debug connection's file, sorted by severity
 * for the panel under the terminal. ssh's own lines start `debug1:`…`debug3:`; Skein's start
 * `skein: ` (src/logging/debug.rs); the rest is what ssh says at its normal level: errors,
 * warnings, the banner.
 */

export type DebugKind = 'error' | 'warning' | 'skein' | 'debug1' | 'debug2' | 'debug3' | 'info';

/** What ssh says when a connection fails (its own words, at any level but debug). */
const ERROR =
  /permission denied|connection refused|host key verification failed|could not resolve hostname|connection timed out|operation timed out|no route to host|connection closed by|connection reset by|too many authentication failures|unable to negotiate|kex_exchange_identification|bad configuration option|remote host identification has changed|^error:|^fatal:|^ssh: /i;
const WARNING = /^warning:/i;

export function debugKind(line: string): DebugKind {
  if (line.startsWith('skein: ')) return 'skein';
  const level = /^debug([123]):/.exec(line);
  if (level) return `debug${level[1]}` as DebugKind;
  if (ERROR.test(line)) return 'error';
  if (WARNING.test(line) || /^@+$/.test(line.trim())) return 'warning';
  return 'info';
}

/** The panel's filter: everything, down to debug1, or only what went wrong. */
export type DebugFilter = 'all' | 'debug1' | 'problems';

export function shown(kind: DebugKind, filter: DebugFilter): boolean {
  if (filter === 'all') return true;
  if (filter === 'debug1') return kind !== 'debug2' && kind !== 'debug3';
  return kind === 'error' || kind === 'warning';
}

/** The connect dialog's levels, as ssh names them. */
export const DEBUG_LEVELS = [
  { level: 1, flag: '-v', what: 'the steps of the connection' },
  { level: 2, flag: '-vv', what: 'and the key exchange in detail' },
  { level: 3, flag: '-vvv', what: 'everything ssh can say' },
] as const;
