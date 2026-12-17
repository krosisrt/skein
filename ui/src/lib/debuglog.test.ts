import { describe, expect, it } from 'vitest';
import { debugKind, shown } from './debuglog';

describe('debug mode lines', () => {
  it('sorts lines by severity', () => {
    expect(debugKind('skein: ssh -G: user pg')).toBe('skein');
    expect(debugKind('debug1: Connecting to db1 [10.0.0.5] port 22.')).toBe('debug1');
    expect(debugKind('debug3: send packet: type 5')).toBe('debug3');
    // A debug line keeps its level even when it quotes an error's words.
    expect(debugKind('debug1: Next authentication method: password; Permission denied')).toBe('debug1');
    for (const e of [
      'pg@db1: Permission denied (publickey).',
      'ssh: connect to host db1 port 22: Connection refused',
      'Host key verification failed.',
      'ssh: Could not resolve hostname nope: nodename nor servname provided, or not known',
      'kex_exchange_identification: read: Connection reset by peer',
      'Unable to negotiate with 10.0.0.5 port 22: no matching host key type found.',
      'error: some failure',
    ]) {
      expect(debugKind(e), e).toBe('error');
    }
    expect(debugKind("Warning: Permanently added 'db1' (ED25519) to the list of known hosts.")).toBe('warning');
    expect(debugKind('@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@')).toBe('warning');
    expect(debugKind('Authenticated to db1 ([10.0.0.5]:22) using "publickey".')).toBe('info');
  });

  it('filters', () => {
    expect(shown('debug3', 'all')).toBe(true);
    expect(shown('debug3', 'debug1')).toBe(false);
    expect(shown('skein', 'debug1')).toBe(true);
    expect(shown('error', 'problems')).toBe(true);
    expect(shown('info', 'problems')).toBe(false);
  });
});
