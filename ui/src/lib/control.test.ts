import { describe, expect, it } from 'vitest';
import { atLoginPrompt, listTabs, needsConfirm, pasteData, withCwd } from './control';
import type { Tab } from './tabs.svelte';

function tab(key: number, kind: 'local' | 'ssh', target: string | null, state: Tab['state']): Tab {
  return {
    key, kind, target, title: target ?? 'zsh', color: null, state, sessionId: 1, logPath: null, logError: null,
    logFailed: false, endText: null, cols: 80, rows: 24, inBroadcast: true, deferred: false, cwd: null,
  };
}

describe('skein run from other apps', () => {
  it('lists the tabs that can take text', () => {
    const all = [tab(1, 'local', null, 'running'), tab(2, 'ssh', 'gitea', 'running'), tab(3, 'ssh', 'gpu1', 'disconnected')];
    expect(listTabs(all)).toEqual([
      { id: '1', title: 'zsh', host: null },
      { id: '2', title: 'gitea', host: 'gitea' },
    ]);
  });

  it('asks first, except in a new local tab or on a trusted host', () => {
    expect(needsConfirm(true, null, [])).toBe(false);
    expect(needsConfirm(false, null, [])).toBe(true);
    expect(needsConfirm(true, 'prod', [])).toBe(true);
    expect(needsConfirm(false, 'prod', [])).toBe(true);
    expect(needsConfirm(true, 'lab', ['lab'])).toBe(false);
    expect(needsConfirm(false, 'lab', ['lab'])).toBe(false);
  });

  it('changes folder first', () => {
    expect(withCwd(null, 'make')).toBe('make');
    expect(withCwd('/srv/app', 'make')).toBe("cd -- '/srv/app' && make");
    expect(withCwd("/tmp/it's", 'ls')).toBe("cd -- '/tmp/it'\\''s' && ls");
  });

  it('frames the text as a paste, then Enter', () => {
    expect(pasteData('ls -la', true, false)).toBe('ls -la\r');
    expect(pasteData('echo a\necho b', true, true)).toBe('\x1b[200~echo a\recho b\x1b[201~\r');
    expect(pasteData('echo a\r\necho b', false, false)).toBe('echo a\recho b');
  });

  it('sees a login question on the last line', () => {
    expect(atLoginPrompt("ops@db-1's password: ")).toBe(true);
    expect(atLoginPrompt("Enter passphrase for key '/home/u/.ssh/id_ed25519': ")).toBe(true);
    expect(atLoginPrompt('Are you sure you want to continue connecting (yes/no/[fingerprint])? ')).toBe(true);
    expect(atLoginPrompt('Verification code: ')).toBe(true);
    expect(atLoginPrompt('\x1b[1mPassword:\x1b[0m ')).toBe(true);
    expect(atLoginPrompt('Last login: Mon\r\n\x1b[32mops@db-1\x1b[0m:~$ ')).toBe(false);
    expect(atLoginPrompt('reset password docs\r\n~ ❯ ')).toBe(false);
    expect(atLoginPrompt('')).toBe(false);
  });
});
