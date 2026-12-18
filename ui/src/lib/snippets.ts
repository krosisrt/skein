/**
 * The macro list (SKEIN-30, docs/next/snippets.md; "Snippets" until 2026-12-17): the macros as a searchable library beside
 * the terminal, and the aliases (SKEIN-49). The pure parts, tested in snippets.test.ts: the order
 * (this tab's first), the search, what a row shows, what "Type" may type, and a new alias.
 */
import { rank } from './fuzzy';
import { aliasProblem, forEdit, whereText, type AliasData, type MacroData } from './macroEdit';

export interface Snippet {
  macro: MacroData;
  /** Its file in `macros/` (for Edit). */
  file: string;
  /** It applies to the focused tab, so it can run there. */
  here: boolean;
  /** Where it applies, in words. */
  where: string;
}

/** The macro files as the library: this tab's first, then the others; each group by name.
 *  `here`: the names of the macros that apply to the focused tab (the pane's `macroList`). */
export function library(files: readonly { file: string; macro: MacroData | null }[], here: readonly string[]): Snippet[] {
  const on = new Set(here);
  const out: Snippet[] = [];
  for (const f of files) {
    if (!f.macro) continue;
    const m = f.macro;
    out.push({ macro: m, file: f.file, here: on.has(m.name), where: whereText(m.groups, m.hosts, m.where ?? '') });
  }
  return out.sort((a, b) => Number(b.here) - Number(a.here) || a.macro.name.localeCompare(b.macro.name));
}

/** All the text a step sends, for the search. */
function sentText(m: MacroData): string {
  return m.steps.map((s) => ('send' in s ? forEdit(s.send) : '')).join(' ');
}

/** The library filtered by a query over name, description, keys and what it sends; the best
 *  matches first within each group (this tab's, then the others). An empty query keeps the order. */
export function search(items: readonly Snippet[], query: string): Snippet[] {
  if (!query.trim()) return [...items];
  const hits = rank(query, [...items], (s) => [s.macro.name, s.macro.description ?? '', s.macro.keys ?? '', sentText(s.macro)]);
  return hits.sort((a, b) => Number(b.item.here) - Number(a.item.here) || b.match.score - a.match.score).map((h) => h.item);
}

/** What a row shows under its name: the first thing it sends, as the editor shows it. */
export function preview(m: MacroData): string {
  for (const s of m.steps) if ('send' in s) return forEdit(s.send).replace(/\\r$/, '');
  return '';
}

export function sendsSecret(m: MacroData): boolean {
  return m.steps.some((s) => 'send' in s && /\{\{\s*secret:/.test(s.send));
}

/** Why "Type" (⌥-click) cannot type this macro, or null when it can: only a macro of `send`
 *  steps, and never one that sends a secret (it would be typed where it can be seen). */
export function typeRefusal(m: MacroData): string | null {
  if (m.steps.some((s) => !('send' in s))) return `${m.name} waits or pauses between its steps: run it instead.`;
  if (sendsSecret(m)) return `${m.name} sends a secret: run it instead, so the secret is never typed on screen.`;
  return null;
}

/** The text to type: the macro's sends, without the Enter at the end, so the user can edit
 *  the line before running it. */
export function withoutFinalEnter(text: string): string {
  return text.replace(/[\r\n]+$/, '');
}

// ----- Aliases (SKEIN-49) -----

export interface AliasSnippet {
  alias: AliasData;
  /** It expands in the focused tab: of the aliases with its word, the one that applies there. */
  here: boolean;
  /** Where it applies, in words. */
  where: string;
}

const sameAlias = (a: AliasData, b: AliasData) =>
  a.name === b.name && a.expansion === b.expansion && (a.hosts ?? []).join('\n') === (b.hosts ?? []).join('\n') && (a.groups ?? []).join('\n') === (b.groups ?? []).join('\n');

/** `aliases.toml` as the library: the aliases that expand in the focused tab first, then the
 *  others; each group by word. `here`: the pane's aliases (the one that wins for each word). */
export function aliasLibrary(all: readonly AliasData[], here: readonly AliasData[]): AliasSnippet[] {
  return all
    .map((a) => ({ alias: a, here: here.some((h) => sameAlias(h, a)), where: whereText(a.groups, a.hosts) }))
    .sort((a, b) => Number(b.here) - Number(a.here) || a.alias.name.localeCompare(b.alias.name));
}

/** The aliases filtered by a query over the word and its expansion, as `search` does. */
export function searchAliases(items: readonly AliasSnippet[], query: string): AliasSnippet[] {
  if (!query.trim()) return [...items];
  const hits = rank(query, [...items], (s) => [s.alias.name, s.alias.expansion]);
  return hits.sort((a, b) => Number(b.item.here) - Number(a.item.here) || b.match.score - a.match.score).map((h) => h.item);
}

/** What a click on an alias types: its expansion, up to the first `{{1}}` it takes, so the words
 *  can be typed after it. Not the word itself: typed by Skein, it would not be expanded. */
export function aliasTypeText(expansion: string): string {
  const i = expansion.search(/\{\{\d+\}\}/);
  return i < 0 ? expansion : expansion.slice(0, i);
}

/** Why an alias cannot be added from the panel, or null: the editor's rules, and not a second
 *  alias with the same word for the same place. `host`: for this host only; null: every session. */
export function newAliasProblem(name: string, expansion: string, host: string | null, all: readonly AliasData[]): string | null {
  const word = name.trim();
  const problem = aliasProblem(word, expansion);
  if (problem) return problem;
  const twin = all.find((a) => a.name === word && !(a.groups ?? []).length && ((a.hosts ?? []).join('\n') === (host ?? '')));
  if (twin) return `${word} is already an alias ${host ? `for ${host}` : 'for every session'} (${twin.expansion}): edit it in Settings.`;
  return null;
}

/** The aliases with a new one added: every session, or this host only. */
export function withNewAlias(all: readonly AliasData[], name: string, expansion: string, host: string | null): AliasData[] {
  const a: AliasData = { name: name.trim(), expansion: expansion.trim() };
  if (host) a.hosts = [host];
  return [...all, a];
}
