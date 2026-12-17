import { describe, expect, it } from 'vitest';
import { isAdopt, workspaceKey } from './window';

describe('windows (SKEIN-19)', () => {
  it('keeps the first window’s workspace under the old key, the others under their label', () => {
    expect(workspaceKey('skein.workspace', 'main')).toBe('skein.workspace');
    expect(workspaceKey('skein.workspace', 'main-2')).toBe('skein.workspace:main-2');
  });

  it('opens only a session it can trust from another window', () => {
    const ok = { kind: 'copy', session: { kind: 'ssh', target: 'lab-03', title: 'lab-03', color: null } };
    expect(isAdopt(ok)).toBe(true);
    expect(isAdopt({ kind: 'copy', session: { kind: 'local', target: null, title: 'zsh', color: null } })).toBe(true);
    expect(isAdopt({ kind: 'copy', session: { kind: 'ssh', target: '-oProxyCommand=x', title: 'x', color: null } })).toBe(false);
    expect(isAdopt({ kind: 'move' })).toBe(false);
    const moved = { kind: 'move', session: { kind: 'local', target: null, title: 'zsh', color: null }, sessionId: 4, screen: '$ ls', logPath: null, logError: null, user: 'me' };
    expect(isAdopt(moved)).toBe(true);
    expect(isAdopt({ ...moved, sessionId: '4' })).toBe(false);
    expect(isAdopt(null)).toBe(false);
  });
});
