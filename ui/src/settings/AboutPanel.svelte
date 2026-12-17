<script lang="ts">
  /**
   * Settings › About (theme-kit §4a, T12): the version and build, where skein keeps its files,
   * and the keyboard shortcuts. Pinned at the bottom of the sidebar.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { SettingRow, SettingsSection } from '@krosis/theme-kit/svelte';
  import { platform } from '$lib/platform';
  import { shortcutList } from '$lib/shortcuts';

  interface About {
    version: string;
    build: string;
    config_dir: string | null;
    log_dir: string | null;
  }

  let about = $state<About | null>(null);
  let error = $state('');
  const shortcuts = shortcutList(platform(navigator.userAgent));

  onMount(() => {
    invoke<About>('about_info')
      .then((a) => (about = a))
      .catch((e) => (error = String(e)));
  });
</script>

<div class="about">
  {#if error}<p class="error">{error}</p>{/if}
  <!-- The one display size (STYLE.md, Type and shape): the app's name, 22 px, as Kairo's About. -->
  <div class="logo-row"><span class="app-name">Skein</span></div>
  <SettingsSection title="Version">
    <SettingRow label="Version"><span class="value">{about?.version ?? '…'}</span></SettingRow>
    <SettingRow label="Build"><span class="value">{about?.build ?? '…'}</span></SettingRow>
  </SettingsSection>
  <SettingsSection title="Folders" columns={1}>
    <!-- Each path under its label: a path is too long to sit beside it (Mac look, 2026-12-12). -->
    <dl class="folders">
      <dt>Settings</dt>
      <dd class="value path">{about?.config_dir ?? (about ? 'none' : '…')}</dd>
      <dd class="hint">hosts.toml, highlight.toml, aliases.toml, tunnels.toml, and the macros, schemes and themes folders (one file each). Skein reads them again when they change.</dd>
      <dt>Session logs</dt>
      <dd class="value path">{about?.log_dir ?? (about ? 'none' : '…')}</dd>
    </dl>
  </SettingsSection>
  <SettingsSection title="Keyboard shortcuts" columns={1}>
    <dl class="keys">
      {#each shortcuts as s (s.what)}
        <dt>{s.what}</dt>
        <dd><kbd>{s.keys}</kbd></dd>
      {/each}
    </dl>
  </SettingsSection>
</div>

<style>
  .about {
    max-width: 760px;
  }
  .logo-row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 16px;
  }
  .app-name {
    font-size: 22px;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: var(--text-primary);
  }
  .value {
    color: var(--text-primary);
    user-select: text;
    -webkit-user-select: text;
  }
  .path {
    font-family: var(--font-mono);
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .folders {
    margin: 0;
    padding: 8px 0;
  }
  .folders dt {
    margin-top: 8px;
  }
  .folders dt:first-child {
    margin-top: 0;
  }
  .folders dd {
    margin: 2px 0 0;
    text-align: left;
  }
  .hint {
    color: var(--text-tertiary);
    font-size: 12px;
  }
  .keys {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 6px 24px;
    margin: 0;
    padding: 8px 0;
    max-width: 460px;
  }
  dt {
    color: var(--text-secondary);
  }
  dd {
    margin: 0;
    text-align: right;
  }
  kbd {
    font-family: var(--font-system);
    font-size: 12px;
    color: var(--text-primary);
  }
  .error {
    color: var(--danger);
  }
</style>
