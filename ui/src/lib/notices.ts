/**
 * Notices (SKEIN-27, docs/next/notices.md): a background tab's command finished, or went quiet.
 * One `CommandWatch` per tab, fed by its pane: the Enter key, typed or sent by Skein (with the
 * line as the screen shows it, never the keys: D7), output, OSC 133 from a shell that reports its
 * commands, and a 1 s tick with the cursor's line. Pure, so the tests drive it with their own
 * clock.
 *
 * How a command's end is known, best first:
 * 1. OSC 133 (`C` output starts, `D;<exit>` finished): exact, with the exit code. Once a tab has
 *    sent 133, the other two are off for it.
 * 2. The prompt: the cursor's line, up to the cursor, looks like a prompt, and output stopped
 *    for half a second or a key is typed there. Up to the cursor: a right prompt (Powerlevel10k,
 *    starship, fish) is drawn after it, so the whole line does not end like a prompt (SKEIN-48).
 * 3. Quiet: a running command silent for `quietMs` gets a "quiet" notice (it is not finished).
 */

export type NoticeKind = 'done' | 'failed' | 'quiet';

export interface Notice {
  kind: NoticeKind;
  /** The exit code, when the shell reported it (OSC 133). */
  exit: number | null;
  /** How long the command ran (or, for quiet, how long it has run). */
  ranMs: number;
  /** The command as the screen showed it at Enter. */
  command: string;
}

export interface NoticeConfig {
  /** Only commands that ran at least this long (`notice_after_s`). */
  afterMs: number;
  /** A running command silent this long gets a quiet notice; 0: never (`notice_quiet_s`). */
  quietMs: number;
  /** The prompt, for shells without OSC 133 (`prompt`); null: the built-in one. */
  prompt: RegExp | null;
}

/**
 * How most prompts end: `$ `, `# `, `% `, `> `, `❯ `, `➜ ` at the end of the line; a `~` standing
 * alone there (`user@web1 ~ `, not `main.c~`); or oh-my-zsh's default theme, which ends with the
 * folder (`➜  src `, `➜  src git:(main) ✗ `). That one is matched whole: `➜  src make` is a command
 * whose Enter has not been echoed yet, not a prompt.
 */
export const DEFAULT_PROMPT = /[$#%>❯➜]\s*$|(?:^|\s)~\s*$|^\s*(?:\(\S+\)\s+)?➜\s{2,}\S+(?:\s+git:\(\S*\)(?:\s+✗)?)?\s*$/;
/** Output must have stopped this long before a prompt line counts. */
export const SETTLE_MS = 500;

export const DEFAULT_NOTICES: NoticeConfig = { afterMs: 15_000, quietMs: 0, prompt: null };

/** The settings as `hosts.toml` resolves them, read safely (a bad pattern: the built-in one). */
export function noticeConfig(afterS: unknown, quietS: unknown, prompt: unknown): NoticeConfig {
  const secs = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v * 1000 : d);
  let re: RegExp | null = null;
  if (typeof prompt === 'string' && prompt && prompt.length <= 200) {
    try {
      re = new RegExp(prompt);
    } catch {
      re = null;
    }
  }
  return { afterMs: secs(afterS, DEFAULT_NOTICES.afterMs), quietMs: secs(quietS, 0), prompt: re };
}

export class CommandWatch {
  cfg: NoticeConfig;
  /** The shell reports its commands (OSC 133): the prompt and the Enter key are not used. */
  reports = false;
  private running = false;
  private startedAt = 0;
  private lastOutput = 0;
  private command = '';
  private quietSent = false;

  constructor(cfg: NoticeConfig = DEFAULT_NOTICES) {
    this.cfg = cfg;
  }

  get isRunning(): boolean {
    return this.running;
  }

  /** The command running now and since when (SKEIN-44: the title bar shows it). */
  get current(): { command: string; since: number } | null {
    return this.running ? { command: this.command, since: this.startedAt } : null;
  }

  /** The session ended: nothing runs there any more, and no notice comes of it. */
  stop() {
    this.running = false;
  }

  /** The user says the command is not running (the title bar's Dismiss, SKEIN-48): it is
   *  forgotten, and no notice comes of it. The next Enter starts the next one. */
  forget() {
    this.running = false;
  }

  private start(now: number, command: string) {
    this.running = true;
    this.startedAt = now;
    this.lastOutput = now;
    this.command = command.trim();
    this.quietSent = false;
  }

  private finish(now: number, exit: number | null): Notice | null {
    if (!this.running) return null;
    this.running = false;
    const ranMs = now - this.startedAt;
    if (ranMs < this.cfg.afterMs) return null;
    return { kind: exit !== null && exit !== 0 ? 'failed' : 'done', exit, ranMs, command: this.command };
  }

  /** Enter on the normal screen; `line`: the command as the screen shows it (prompt included is
   *  fine: only shown back). A full-screen program's Enter does not start a command. */
  enter(now: number, line: string, altScreen: boolean) {
    if (this.reports || altScreen || !line.trim()) return;
    this.start(now, line);
  }

  /** OSC 133: `A` prompt, `B` command typed, `C` output starts, `D;<exit>` finished. */
  osc133(now: number, data: string, line = ''): Notice | null {
    this.reports = true;
    const [code, arg] = data.split(';');
    if (code === 'C') {
      this.start(now, line);
      return null;
    }
    if (code === 'D') {
      const exit = arg === undefined || arg === '' ? null : Number.parseInt(arg, 10);
      return this.finish(now, Number.isFinite(exit) ? exit : null);
    }
    if (code === 'A' && this.running) return this.finish(now, null);
    return null;
  }

  output(now: number) {
    this.lastOutput = now;
    this.quietSent = false;
  }

  /** Each second: a prompt back after output settled ends the command (shells without 133);
   *  a long silence gives the quiet notice. `line`: the cursor's line up to the cursor. */
  tick(now: number, line: string, altScreen: boolean): Notice | null {
    if (!this.running || altScreen) return null;
    const silent = now - this.lastOutput;
    if (!this.reports && silent >= SETTLE_MS && this.atPrompt(line)) return this.finish(now, null);
    if (this.cfg.quietMs > 0 && !this.quietSent && silent >= this.cfg.quietMs) {
      this.quietSent = true;
      return { kind: 'quiet', exit: null, ranMs: now - this.startedAt, command: this.command };
    }
    return null;
  }

  /** A key other than Enter, before it is sent: typed at a prompt, the command before it has
   *  finished, though output may not have settled yet (typing within the half second does not
   *  leave a command shown as running). `line`: the cursor's line up to the cursor. */
  typing(now: number, line: string, altScreen: boolean): Notice | null {
    if (!this.running || this.reports || altScreen || !this.atPrompt(line)) return null;
    return this.finish(now, null);
  }

  private atPrompt(line: string): boolean {
    return (this.cfg.prompt ?? DEFAULT_PROMPT).test(line);
  }
}

// ----- An Enter that Skein sends (a macro, `skein run`) -----

/** How long an Enter Skein sends waits for the screen to show its line. */
export const ECHO_MS = 500;

/** What the screen should show left of the cursor once `sent`, the text Skein sent since the last
 *  Enter, has echoed: its last line, without bracketed-paste marks. Null when that cannot be
 *  known (nothing printable, or a key such as Tab or ^U whose effect only the shell knows): the
 *  Enter is then not held back. Only compared with the screen, never kept (D7). */
export function echoTarget(sent: string): string | null {
  // eslint-disable-next-line no-control-regex
  const text = sent.replace(/\x1b\[20[01]~/g, '');
  const last = text.slice(Math.max(text.lastIndexOf('\r'), text.lastIndexOf('\n')) + 1);
  // eslint-disable-next-line no-control-regex
  if (!last.trim() || /[\x00-\x1f\x7f]/.test(last)) return null;
  return last.trimEnd();
}

/** The screen left of the cursor (`screenBefore`) shows the echo. */
export function showsEcho(screen: string, target: string): boolean {
  return screen.trimEnd().endsWith(target);
}

/** "4 min 12 s", "38 s", "1 h 3 min". */
export function duration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return s % 60 ? `${m} min ${s % 60} s` : `${m} min`;
  const h = Math.floor(m / 60);
  return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
}

/** The notice in words, for the tab's tooltip and the OS notification. */
export function noticeText(n: Notice): string {
  if (n.kind === 'quiet') return `quiet, running ${duration(n.ranMs)}`;
  const code = n.exit !== null ? ` (exit ${n.exit})` : '';
  return `${n.kind === 'failed' ? 'failed' : 'done'} after ${duration(n.ranMs)}${code}`;
}
