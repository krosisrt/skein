import { describe, expect, it } from 'vitest';
import { autoReconnect, endMessage, endState, failureHint, reconnectDelay } from './exit';

describe('failureHint', () => {
  const lan = 'ssh: connect to host 10.31.0.56 port 22: No route to host\r\n';
  it('points macOS users at the Local Network setting', () => {
    expect(failureHint('ssh', { code: 255, signal: null }, lan, 'mac')).toMatch(/Local Network/);
  });
  it('stays quiet elsewhere', () => {
    expect(failureHint('ssh', { code: 255, signal: null }, lan, 'linux')).toBeNull();
    expect(failureHint('ssh', { code: 255, signal: null }, 'Connection refused', 'mac')).toBeNull();
    expect(failureHint('local', { code: 255, signal: null }, lan, 'mac')).toBeNull();
  });
  it('names the jump host that did not answer (SKEIN-26)', () => {
    const fail = { code: 255, signal: null };
    const jump = 'ssh: connect to host bastion-1 port 22: Connection timed out\r\nConnection closed by UNKNOWN port 65535\r\n';
    expect(failureHint('ssh', fail, jump, 'linux', ['bastion-1'])).toBe('The jump host bastion-1 did not answer (Connection timed out).');
    expect(failureHint('ssh', fail, 'Connection closed by UNKNOWN port 65535\r\n', 'linux', ['edge', 'bastion-1'])).toBe(
      'A jump host on the way (edge → bastion-1) closed the connection.',
    );
    // The host itself, not a jump host: as before.
    expect(failureHint('ssh', fail, 'ssh: connect to host prod port 22: Connection refused\r\n', 'linux', ['bastion-1'])).toBeNull();
  });
});

describe('endState', () => {
  it('reads ssh exits', () => {
    expect(endState('ssh', { code: 0, signal: null })).toBe('closed');
    expect(endState('ssh', { code: 255, signal: null })).toBe('disconnected');
    expect(endState('ssh', { code: 1, signal: null })).toBe('failed');
  });
  it('reads local shell exits', () => {
    expect(endState('local', { code: 255, signal: null })).toBe('failed');
    expect(endState('local', { code: 0, signal: 'Hangup' })).toBe('closed');
  });
  it('says what happened', () => {
    expect(endMessage('disconnected', { code: 255, signal: null })).toBe('Disconnected (exit 255)');
  });
});

describe('auto reconnect', () => {
  it('only for dropped ssh connections set to auto', () => {
    expect(autoReconnect('ssh', 'disconnected', 'auto', 60_000, 0)).toBe(true);
    expect(autoReconnect('ssh', 'disconnected', 'manual', 60_000, 0)).toBe(false);
    expect(autoReconnect('ssh', 'closed', 'auto', 60_000, 0)).toBe(false);
    expect(autoReconnect('local', 'disconnected', 'auto', 60_000, 0)).toBe(false);
  });
  it('a login that fails at once does not loop; retries go on, up to the limit', () => {
    expect(autoReconnect('ssh', 'disconnected', 'auto', 500, 0)).toBe(false);
    expect(autoReconnect('ssh', 'disconnected', 'auto', 500, 3)).toBe(true);
    expect(autoReconnect('ssh', 'disconnected', 'auto', 500, 10)).toBe(false);
  });
  it('backs off', () => {
    expect([0, 1, 2, 3, 4, 9].map(reconnectDelay)).toEqual([1, 2, 5, 10, 30, 30]);
  });
});
