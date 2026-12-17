// `skein list` / `skein run` from other apps (SKEIN-2; the Rust side is src-tauri/src/control.rs).
// The pure parts, tested in control.test.ts; App.svelte wires them to the tabs and the sheet.

import type { Tab } from './tabs.svelte';

/** A `skein run` as the window gets it. */
export interface ControlRun {
  id: number;
  /** "new", or an open tab's id (its key). */
  tab: string;
  host: string | null;
  cwd: string | null;
  enter: boolean;
  text: string;
  /** Hosts whose own settings say "don't ask again". */
  trusted: string[];
}

/** `skein list`'s tabs: the ones that can take text. Ids live only while Skein runs. */
export function listTabs(all: Tab[]): { id: string; title: string; host: string | null }[] {
  return all
    .filter((t) => t.state === 'running' || t.state === 'starting')
    .map((t) => ({ id: String(t.key), title: t.title, host: t.kind === 'ssh' ? t.target : null }));
}

/** Whether the sheet asks first: always, except a new local tab and a host the user trusts
 *  (`run_without_asking` in its own settings). An open local tab always asks. */
export function needsConfirm(isNew: boolean, host: string | null, trusted: string[]): boolean {
  if (host === null) return !isNew;
  return !trusted.includes(host);
}

/** A `cd` first, for text that runs in an open or a remote tab (as `skein::control::with_cwd`). */
export function withCwd(cwd: string | null, text: string): string {
  if (!cwd) return text;
  return `cd -- '${cwd.replaceAll("'", "'\\''")}' && ${text}`;
}

/** What goes to the shell: line breaks as Enter (as xterm.js pastes), framed as a bracketed
 *  paste when the program asked for it, so a multi-line text is not run line by line before
 *  the final Enter; then Enter, unless `--no-enter`. */
export function pasteData(text: string, enter: boolean, bracketed: boolean): string {
  const body = text.replace(/\r?\n/g, '\r');
  return (bracketed ? `\x1b[200~${body}\x1b[201~` : body) + (enter ? '\r' : '');
}

// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]/g;

/** Whether the terminal's last line is a login question (password, passphrase, a host key or
 *  one-time code): text sent now would be the answer. */
export function atLoginPrompt(tail: string): boolean {
  const lines = tail.replace(ANSI, '').split(/\r\n|\n|\r/);
  let last = '';
  for (let i = lines.length - 1; i >= 0; i--) {
    if (lines[i].trim()) {
      last = lines[i];
      break;
    }
  }
  return /(password|passphrase|passcode|verification code|one-time|otp|pin)[^:?]*[:?]\s*$/i.test(last) || /\(yes\/no[^)]*\)\?\s*$/i.test(last);
}
