<script module lang="ts">
  /** The theme selected, kept while the Settings window is open: a tab or section switch no
   *  longer loses it (Kairo's finding, theme-kit TK13). */
  const view = $state<{ selected: string | null }>({ selected: null });
</script>

<script lang="ts">
  /**
   * Settings › Appearance › Themes (theme-kit TK12, TK13; STYLE.md "The settings window";
   * SKEIN-12, SKEIN-34): theme-kit's ThemeList, the built-in themes first, then the files of
   * `themes/`. This keeps the files (the Rust side's `themes_*` commands); applying is the
   * panel's (`onapply`), which owns the settings a theme changes.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { formatTheme, readTheme, readThemes, type Theme, type ThemeEntry, themeId } from '@krosis/theme-kit';
  import { ThemeList } from '@krosis/theme-kit/svelte';
  import { confirmAction } from '$lib/dialog';
  import { customSchemes } from '$lib/customSchemes.svelte';

  let {
    current,
    onapply,
  }: {
    /** The look as it is now, as a theme. */
    current: (id: string, name: string) => Theme;
    onapply: (theme: Theme) => Promise<void>;
  } = $props();

  let themes = $state<ThemeEntry[]>([]);
  let error = $state('');

  async function load() {
    try {
      themes = readThemes(await invoke<{ id: string; text: string }[]>('themes_list'));
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void load();
    const un = listen('themes-changed', () => void load());
    return () => void un.then((f) => f());
  });

  async function save(id: string, name: string) {
    await invoke('theme_save', { id, text: formatTheme(current(id, name)) });
    await load();
  }

  /** Import…: the Open panel (Rust's); a file that reads is kept as it was written. */
  async function importOne(taken: readonly string[]) {
    const file = await invoke<{ name: string; text: string } | null>('theme_pick_file');
    if (!file) return null;
    const stem = file.name.replace(/\.toml$/i, '');
    const { theme } = readTheme(file.text, stem);
    const id = themeId(theme.name || stem, taken);
    await invoke('theme_save', { id, text: file.text });
    await load();
    return { id, name: theme.name };
  }

  async function remove(id: string, name: string) {
    if (!(await confirmAction(`Delete the theme “${name}”?`, 'Its file goes; the look you have now stays as it is.', 'Delete'))) return false;
    await invoke('theme_delete', { id });
    await load();
    return true;
  }
</script>

{#if error}<p class="error">{error}</p>{/if}
<ThemeList
  {themes}
  bind:selected={view.selected}
  custom={customSchemes.byId}
  intro="A theme is the whole look in one file: light or dark, the accent, the window, the terminal colours and the font. Save the look you have now as a theme of your own, or import one (from Kairo too)."
  {onapply}
  onsave={save}
  onimport={importOne}
  onexport={(id, text) => invoke<boolean>('theme_export', { id, text })}
  ondelete={remove}
/>

<style>
  .error {
    margin: 14px 0 0;
    font-size: 12px;
    color: var(--danger);
  }
</style>
