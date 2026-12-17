<script lang="ts">
  /**
   * Settings › Connections (SKEIN-40, docs/connections/PLAN.md "Interface"; it replaces Settings ›
   * SSH config): the ssh config, always read and followed; writing it (D6, off by default); and
   * Skein's own store, skein.db (DESIGN D10): its file, backups, Export… and Import….
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { SettingRow, SettingsSection } from '@krosis/theme-kit/svelte';
  import { hosts } from './hosts.svelte';

  interface StoreInfo {
    path: string;
    bytes: number;
    connections: number;
    skeinOnly: number;
    backupsDir: string;
    backups: string[];
  }

  let status = $state<{ enabled: boolean; skeinFile: string; backups: string } | null>(null);
  let store = $state<StoreInfo | null>(null);
  let error = $state('');
  let note = $state('');

  async function load() {
    try {
      status = await invoke('ssh_write_status');
    } catch (e) {
      error = String(e);
    }
    try {
      store = await invoke('store_info');
    } catch (e) {
      error = `The connection store: ${e}`;
    }
    void hosts.load();
  }
  onMount(load);

  async function set(on: boolean) {
    error = '';
    try {
      await invoke('ssh_write_enable', { on });
      await load();
      hosts.writes = on;
    } catch (e) {
      error = String(e);
    }
  }

  async function syncNow() {
    error = '';
    note = '';
    try {
      await invoke('store_sync_now');
      await load();
      const n = hosts.list.review?.length ?? 0;
      note = n ? `Synced: ${n} to review in the host list.` : 'Synced: Skein and ~/.ssh/config agree.';
    } catch (e) {
      error = String(e);
    }
  }

  async function exportAll() {
    error = '';
    note = '';
    try {
      if (await invoke<boolean>('store_export')) note = 'Exported.';
    } catch (e) {
      error = String(e);
    }
  }

  async function importFile() {
    error = '';
    note = '';
    try {
      const r = await invoke<{ added: number; updated: number; skipped: string[] } | null>('store_import');
      if (r) {
        note = `Imported: ${r.added} added, ${r.updated} updated${r.skipped.length ? `; left out: ${r.skipped.join('; ')}` : ''}.`;
        await load();
      }
    } catch (e) {
      error = String(e);
    }
  }

  function size(bytes: number): string {
    return bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  }

  const configHosts = $derived(hosts.list.hosts.filter((h) => h.owner !== 'skein' && h.state !== 'missing').length);
</script>

<div class="panel">
  {#if error}<p class="error">{error}</p>{/if}
  {#if note}<p class="note">{note}</p>{/if}

  <SettingsSection title="~/.ssh/config" columns={1}>
    <SettingRow
      label="Read and followed"
      hint="Skein reads the config at start and whenever a file of it changes: new hosts are added, changed ones follow, and a host that disappears is kept until you choose."
    >
      <span class="value">{configHosts} {configHosts === 1 ? 'host' : 'hosts'} in {hosts.list.files.length} {hosts.list.files.length === 1 ? 'file' : 'files'}</span>
      <button class="tk-btn" onclick={syncNow}>Sync Now</button>
    </SettingRow>
    <SettingRow label="Let Skein add and edit hosts in ~/.ssh/config" for="c-writes" hint="Off by default. When on, a new host can be kept in Skein and ~/.ssh/config, so ssh <name> works in any terminal.">
      <input id="c-writes" type="checkbox" checked={status?.enabled ?? false} disabled={!status} onchange={(e) => set(e.currentTarget.checked)} />
    </SettingRow>
    <ul class="facts">
      <li>
        New hosts go into their own file{status ? `, ${status.skeinFile}` : ''}. The first time, one line is added at the top of
        <code>~/.ssh/config</code>: <code>Include config.d/skein.conf</code>.
      </li>
      <li>Editing a host changes only its block's lines; comments, order and spacing stay. A block edited by hand in Skein's file is asked about, never overwritten.</li>
      <li>
        Every write shows the exact change first, keeps the file's permissions, backs it up{status ? ` in ${status.backups}` : ''}
        (the last 10 per file) and is checked with <code>ssh -G</code>; if the check fails, nothing is changed.
      </li>
      <li>Never written: <code>Host *</code> and other patterns, <code>Match</code> blocks, files outside <code>~/.ssh</code>.</li>
    </ul>
  </SettingsSection>

  <SettingsSection title="Skein's connections" columns={1}>
    {#if store}
      <SettingRow label="Store" hint="Skein's own list of hosts: what it adds to the config's (folders, history) and the hosts kept in Skein only.">
        <span class="value" title={store.path}>{store.connections} {store.connections === 1 ? 'host' : 'hosts'}, {store.skeinOnly} in Skein only · {size(store.bytes)}</span>
      </SettingRow>
      <SettingRow label="Backups" hint="A copy each day the store changes; the last 7 are kept. {store.backupsDir}">
        <span class="value">{store.backups.length ? `${store.backups.length}, the last ${store.backups[0].replace(/^skein-|\.db$/g, '')}` : 'none yet'}</span>
      </SettingRow>
      <SettingRow label="Move to another computer" hint="Every host and folder as one TOML file (no history, no secrets). Import merges by id: a host already there is updated.">
        <button class="tk-btn" onclick={exportAll}>Export…</button>
        <button class="tk-btn" onclick={importFile}>Import…</button>
      </SettingRow>
      <p class="path tk-mono">{store.path}</p>
    {:else}
      <p class="value">The store is not open{hosts.list.storeError ? `: ${hosts.list.storeError}` : ''}.</p>
    {/if}
  </SettingsSection>
</div>

<style>
  .panel {
    max-width: 680px;
    font-size: 12px;
    color: var(--text-secondary);
    line-height: 1.55;
  }
  .value {
    color: var(--text-secondary);
    white-space: nowrap;
  }
  .facts {
    margin: 8px 0 0;
    padding-left: 18px;
  }
  .path {
    margin: 6px 0 0;
    color: var(--text-tertiary);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .error {
    color: var(--group-prod);
  }
  .note {
    color: var(--text-primary);
  }
</style>
