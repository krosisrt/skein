/**
 * The user's own colour schemes (theme-kit DESIGN T4, TK5; as Kairo's lib/customSchemes): the
 * files of `schemes/` beside hosts.toml, read as theme-kit schemes. Both windows keep this list:
 * the terminals are painted from it, and the settings choose from it. The Rust side emits
 * `schemes-changed` after every save or delete.
 */

import { invoke } from '@tauri-apps/api/core';
import { BUILTIN_SCHEMES, readScheme, type Scheme } from '@krosis/theme-kit';

export interface CustomSchemes {
  /** The schemes that read well, by id (the file name). */
  byId: Record<string, Scheme>;
  /** Files that are not schemes: the id and why. */
  problems: Record<string, string>;
}

/**
 * Scheme files as schemes. A file named as a built-in is left out (a custom id never shadows a
 * built-in), as is one that is not a scheme: both are listed in `problems`.
 */
export function readCustomSchemes(files: readonly { id: string; text: string }[]): CustomSchemes {
  const out: CustomSchemes = { byId: {}, problems: {} };
  for (const f of files) {
    if (Object.hasOwn(BUILTIN_SCHEMES, f.id)) {
      out.problems[f.id] = 'has the name of a built-in scheme';
      continue;
    }
    try {
      out.byId[f.id] = readScheme(f.text, f.id).scheme;
    } catch (e) {
      out.problems[f.id] = e instanceof Error ? e.message : String(e);
    }
  }
  return out;
}

export const customSchemes = $state<CustomSchemes>({ byId: {}, problems: {} });

/** The custom schemes in the shape the pickers take (theme-kit `schemeGroups`, `SchemeSelect`). */
export function customList(): Pick<Scheme, 'id' | 'name' | 'appearance'>[] {
  return Object.values(customSchemes.byId).map(({ id, name, appearance }) => ({ id, name, appearance }));
}

/** Read the schemes folder again. A failure leaves the list as it was. */
export async function loadCustomSchemes(): Promise<void> {
  try {
    const next = readCustomSchemes(await invoke<{ id: string; text: string }[]>('schemes_list'));
    customSchemes.byId = next.byId;
    customSchemes.problems = next.problems;
  } catch (e) {
    console.error("Couldn't read the schemes folder:", e);
  }
}

/** Reads the folder now and again on every `schemes-changed`; returns the unlisten. */
export async function watchCustomSchemes(): Promise<() => void> {
  void loadCustomSchemes();
  try {
    const { listen } = await import('@tauri-apps/api/event');
    return await listen('schemes-changed', () => void loadCustomSchemes());
  } catch {
    return () => {}; // outside Tauri
  }
}
