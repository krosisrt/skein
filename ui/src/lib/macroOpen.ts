/**
 * The main window asks Settings › Macros to show a macro (Edit in the snippets panel) or a new
 * draft (Save Selection as Macro, a recording: SKEIN-30). The request waits in localStorage,
 * which both windows share, so a Settings window opened just now still finds it; an event tells
 * one already open. Nothing is saved until the user presses Save there.
 */
import type { MacroData } from './macroEdit';

const KEY = 'skein.macroOpen';

/** A macro's file, a new draft, or the aliases' table (Edit on an alias in Snippets, SKEIN-49). */
export type MacroOpen = { file: string } | { draft: MacroData } | { aliases: true };

export async function requestMacroOpen(req: MacroOpen): Promise<void> {
  try {
    localStorage.setItem(KEY, JSON.stringify(req));
  } catch {
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke('open_settings', { section: 'macros' });
  try {
    const { emitTo } = await import('@tauri-apps/api/event');
    await emitTo('settings', 'macro-open', null);
  } catch {
    /* a window opened just now reads the request when it starts */
  }
}

/** The request, once: read and removed. */
export function takeMacroOpen(): MacroOpen | null {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return null;
    localStorage.removeItem(KEY);
    const v = JSON.parse(raw) as unknown;
    if (v && typeof v === 'object' && 'aliases' in v && v.aliases === true) return { aliases: true };
    if (v && typeof v === 'object' && 'file' in v && typeof v.file === 'string') return { file: v.file };
    if (v && typeof v === 'object' && 'draft' in v && v.draft && typeof v.draft === 'object') return { draft: v.draft as MacroData };
  } catch {
    /* not kept, or not ours */
  }
  return null;
}
