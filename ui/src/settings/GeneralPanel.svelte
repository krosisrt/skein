<script lang="ts">
  /**
   * Settings › General (owner, 2026-12-13: General first, as Kairo's and macOS apps; theme-kit
   * STYLE "The settings window"): what every session gets unless its group or host says
   * otherwise, the `[defaults]` of hosts.toml that are not about looks. Each change is written at
   * once, with the "Saved" note.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { SettingRow, SettingsSection } from '@krosis/theme-kit/svelte';
  import { flashSaved } from '$lib/saved.svelte';
  import { platform } from '$lib/platform';
  import type { SystemUpdates } from '$lib/updates.svelte';

  interface Resolved {
    key: string;
    value: unknown;
  }

  let values = $state<Record<string, unknown>>({});
  let error = $state('');
  /** Look for a new version at launch and once a day (SKEIN-57; `[app] check_updates`, on unless
   *  it says false). macOS only: the only release that carries an update. */
  const updatesHere = platform(navigator.userAgent) === 'mac';
  let checkUpdates = $state(true);
  /** Linux: the system updates Skein while it is closed (SKEIN-64); said, when it does. */
  let system = $state<SystemUpdates | null>(null);
  if (!updatesHere) invoke<SystemUpdates>('update_system').then((s) => (system = s)).catch(() => {});

  /** Where Download saves (SKEIN-43): a chosen folder, or the system's Downloads. */
  interface DownloadDir {
    path: string;
    /** Under the home as ~/… */
    shown: string;
    chosen: boolean;
    missing: boolean;
  }
  let downloads = $state<DownloadDir | null>(null);

  async function load() {
    try {
      const v = await invoke<{ defaults: Resolved[]; app?: { check_updates?: boolean | null } }>('appearance_settings');
      values = Object.fromEntries(v.defaults.map((r) => [r.key, r.value]));
      checkUpdates = v.app?.check_updates !== false;
      downloads = await invoke<DownloadDir>('files_download_dir');
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  async function chooseDownloads() {
    try {
      if (await invoke<string | null>('files_choose_download_dir')) flashSaved();
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  async function resetDownloads() {
    try {
      await invoke('app_setting_set', { key: 'download_dir', value: null });
      flashSaved();
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void load();
    const un = listen('hosts-changed', () => void load());
    return () => void un.then((f) => f());
  });

  async function setCheckUpdates(on: boolean) {
    checkUpdates = on;
    try {
      await invoke('app_setting_set', { key: 'check_updates', value: on ? null : 'false' });
      flashSaved();
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  async function set(key: string, value: unknown) {
    values[key] = value;
    try {
      await invoke('defaults_setting_set', { key, value });
      flashSaved();
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  const num = (k: string, d = 0) => {
    const n = Number(values[k]);
    return Number.isFinite(n) ? n : d;
  };
  /** A whole number of seconds from a field, 0 or more; empty is 0. */
  const secs = (raw: string) => Math.max(0, Math.round(Number(raw) || 0));
</script>

<div class="general">
  {#if error}<p class="error">{error}</p>{/if}

  <SettingsSection title="Sessions">
    <SettingRow label="Log every session" for="g-log" hint="Output only, never what is typed. A host can be left unlogged.">
      <input id="g-log" type="checkbox" checked={values.log !== false} onchange={(e) => void set('log', e.currentTarget.checked)} />
    </SettingRow>
    <SettingRow label="Ask before a paste of several lines" for="g-paste">
      <input id="g-paste" type="checkbox" checked={values.confirm_paste !== false} onchange={(e) => void set('confirm_paste', e.currentTarget.checked)} />
    </SettingRow>
    <SettingRow label="Reconnect when the connection drops" for="g-reconnect">
      <input
        id="g-reconnect"
        type="checkbox"
        checked={values.reconnect === 'auto'}
        onchange={(e) => void set('reconnect', e.currentTarget.checked ? 'auto' : 'manual')}
      />
    </SettingRow>
    <SettingRow label="Keep-alive" for="g-keepalive" hint="Seconds between keep-alive messages; 0 leaves it to the ssh config.">
      <input
        id="g-keepalive"
        class="num"
        type="number"
        min="0"
        max="3600"
        value={num('keepalive')}
        onchange={(e) => {
          const n = secs(e.currentTarget.value);
          void set('keepalive', n > 0 ? n : null);
        }}
      />
    </SettingRow>
    <SettingRow label="Login prompts" for="g-prompts" hint="Passwords and passphrases: asked in the terminal, as plain ssh, or in Skein's dialog (which can keep them in the keychain).">
      <select id="g-prompts" value={String(values.prompts ?? 'terminal')} onchange={(e) => void set('prompts', e.currentTarget.value)}>
        <option value="terminal">In the terminal</option>
        <option value="dialog">In Skein's dialog</option>
      </select>
    </SettingRow>
  </SettingsSection>

  <SettingsSection title="When a command ends in the background">
    <SettingRow label="Notices" for="g-notices" hint="A tab not shown, or in a window that is not in front.">
      <select id="g-notices" value={String(values.notices ?? 'badge')} onchange={(e) => void set('notices', e.currentTarget.value)}>
        <option value="badge">Mark the tab</option>
        <option value="notify">Mark the tab and notify</option>
        <option value="off">Nothing</option>
      </select>
    </SettingRow>
    <SettingRow label="Only commands longer than" for="g-after" hint="Seconds.">
      <input
        id="g-after"
        class="num"
        type="number"
        min="0"
        max="86400"
        value={num('notice_after_s', 15)}
        onchange={(e) => void set('notice_after_s', secs(e.currentTarget.value))}
      />
    </SettingRow>
    <SettingRow label="Quiet for" for="g-quiet" hint="Seconds without output before a running command gets a notice; 0: never.">
      <input
        id="g-quiet"
        class="num"
        type="number"
        min="0"
        max="86400"
        value={num('notice_quiet_s', 0)}
        onchange={(e) => void set('notice_quiet_s', secs(e.currentTarget.value))}
      />
    </SettingRow>
    <SettingRow label="Prompt" for="g-prompt" wide hint="How a prompt ends, for shells that do not report their commands (a regular expression); empty: $ # % > ❯ ➜ or a lone ~ at the end of the line, and oh-my-zsh’s default prompt.">
      <input
        id="g-prompt"
        class="mono"
        type="text"
        spellcheck="false"
        placeholder={'for example [$#%>❯]\\s*$'}
        value={typeof values.prompt === 'string' ? values.prompt : ''}
        onchange={(e) => void set('prompt', e.currentTarget.value.trim() || null)}
      />
    </SettingRow>
  </SettingsSection>

  <SettingsSection title="Files">
    <SettingRow label="Downloads go to" wide hint="Download and a double-click in the Files panel save here; Download To… asks each time.">
      <div class="folder">
        <span class="path" class:missing={downloads?.missing} title={downloads?.path ?? ''}
          >{downloads?.shown ?? '…'}{downloads?.missing ? ' (not there)' : ''}</span
        >
        <button type="button" class="tk-btn" onclick={() => void chooseDownloads()}>Choose…</button>
        {#if downloads?.chosen}<button type="button" class="tk-btn" onclick={() => void resetDownloads()}>Use Downloads</button>{/if}
      </div>
    </SettingRow>
    <SettingRow
      label="Offer to set up shells that do not report their folder"
      for="g-folder-setup"
      hint="The Files panel then offers to add a few lines to ~/.bashrc or ~/.zshrc on such a host, asked first. Off: never offered (servers you may not change). Per group or host in Host settings."
    >
      <input id="g-folder-setup" type="checkbox" checked={values.folder_setup === true} onchange={(e) => void set('folder_setup', e.currentTarget.checked)} />
    </SettingRow>
  </SettingsSection>

  {#if updatesHere}
    <SettingsSection title="Updates">
      <SettingRow label="Check for updates automatically" for="g-updates" hint="After Skein starts and then once a day; a new version shows in the title bar. Skein › Check for Updates… asks at any time.">
        <input id="g-updates" type="checkbox" checked={checkUpdates} onchange={(e) => void setCheckUpdates(e.currentTarget.checked)} />
      </SettingRow>
    </SettingsSection>
  {:else if system?.managed}
    <SettingsSection title="Updates">
      <p class="hint">{system.update ? `Skein ${system.update.version} is ready: it installs within a few minutes of closing Skein.` : 'New versions install by themselves, while Skein is closed. The title bar says when one is waiting.'}</p>
    </SettingsSection>
  {/if}

  <p class="hint">
    Sessions and notices: every host gets these unless its group or its own settings say otherwise (Host settings, or <code>[group."…"]</code> and
    <code>[host."…"]</code> in <code>hosts.toml</code>).
  </p>
</div>

<style>
  .general {
    max-width: 760px;
  }
  .error {
    color: var(--danger);
    font-size: 12px;
  }
  .hint {
    margin: 10px 0 0;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-tertiary);
  }
  input.num {
    width: 80px;
  }
  input[type='number'],
  input[type='text'],
  select {
    height: 24px;
    padding: 0 6px;
    background: var(--bg-sidebar);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    font: inherit;
    font-size: 12px;
  }
  input.mono {
    width: 100%;
    font-family: var(--font-mono);
  }
  input::placeholder {
    color: var(--text-tertiary);
  }
  /* At most this wide: the row's control column takes its content's width, and a long path
     would leave the label none (the Mac look, 2026-12-15: "Downloads / go / to"). */
  .folder {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    max-width: 420px;
  }
  /* The folder's path, ellipsed when long (the whole path in its tooltip). */
  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }
  .path.missing {
    color: var(--danger);
  }
</style>
