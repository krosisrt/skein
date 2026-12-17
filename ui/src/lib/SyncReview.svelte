<script lang="ts">
  /**
   * The sync's review sheet (SKEIN-40, docs/connections/PLAN.md "The sync"; mockup
   * docs/mockups/Connections.html, Sync review): what changed in ~/.ssh/config that Skein will
   * not decide alone. Each row has its own choices; a choice that writes the config shows its
   * diff first (D6), as every write does.
   */
  import { invoke } from '@tauri-apps/api/core';
  import LucideIcon from './LucideIcon.svelte';
  import { hosts, type ReviewItem, type SshFields } from './hosts.svelte';

  let { onclose }: { onclose: () => void } = $props();

  const items = $derived(hosts.list.review ?? []);
  let error = $state('');
  let busy = $state(false);
  /** A write waiting for its confirmation: its diff. */
  let plan = $state<{ id: number; diff: string; name: string } | null>(null);
  /** A clash's new name for Skein's host, by id. */
  let names = $state<Record<string, string>>({});

  const FIELDS: [keyof SshFields, string][] = [
    ['hostName', 'Address'],
    ['user', 'User'],
    ['port', 'Port'],
    ['identityFile', 'Key'],
    ['proxyJump', 'Via'],
  ];
  /** The fields that differ: label, the file's, Skein's. */
  function differences(a: SshFields, b: SshFields): [string, string, string][] {
    const v = (x: unknown) => (x === null || x === undefined || x === '' ? '—' : String(x));
    return FIELDS.filter(([k]) => v(a[k]) !== v(b[k])).map(([k, label]) => [label, v(a[k]), v(b[k])]);
  }

  async function act(item: ReviewItem, action: string, extra: Record<string, unknown> = {}) {
    error = '';
    busy = true;
    try {
      await invoke('conn_resolve', { id: item.id, action, other: null, name: null, ...extra });
      await hosts.load();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  async function planWrite(item: ReviewItem, command: 'ssh_plan_write' | 'ssh_plan_put_back') {
    error = '';
    busy = true;
    try {
      const p = await invoke<{ id: number; diff: string }>(command, { id: item.id });
      plan = { ...p, name: item.name };
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  async function write() {
    if (!plan) return;
    busy = true;
    error = '';
    try {
      await invoke('ssh_apply', { id: plan.id });
      plan = null;
      await hosts.load();
    } catch (e) {
      error = String(e);
      plan = null;
    } finally {
      busy = false;
    }
  }

  function back() {
    if (plan) void invoke('ssh_plan_drop', { id: plan.id }).catch(() => {});
    plan = null;
  }

  function close() {
    back();
    onclose();
  }

  const offTitle = 'Writing ~/.ssh/config is off (Settings › Connections)';
</script>

<div class="modal-back tk-backdrop">
  <div class="modal tk-dialog-box" role="dialog" aria-modal="true" aria-labelledby="sync-review-title">
    <h2 id="sync-review-title">~/.ssh/config changed</h2>
    {#if plan}
      <p>Skein will write exactly this for <b>{plan.name}</b>, back the files up in ~/.ssh/.skein-backups, and check the result with <code>ssh -G</code>.</p>
      <pre class="diff">{#each plan.diff.split('\n') as l, i (i)}<span class:add={l.startsWith('+')} class:del={l.startsWith('-') && !l.startsWith('---')} class:file={l.startsWith('---')}>{l}
</span>{/each}</pre>
      {#if error}<p class="error">{error}</p>{/if}
      <div class="tk-dialog-actions">
        <button type="button" class="tk-btn tk-dialog" onclick={back}>Back</button>
        <button type="button" class="tk-btn tk-dialog tk-primary" disabled={busy} onclick={write}>Write</button>
      </div>
    {:else}
      {#if items.length === 0}
        <p class="done"><LucideIcon name="check" size={14} /> Nothing left to review: Skein and ~/.ssh/config agree.</p>
      {:else}
        <p class="intro">Skein keeps every host until you choose; nothing is written to ~/.ssh/config without showing the change first.</p>
      {/if}
      <ul class="items">
        {#each items as item (item.id)}
          <li>
            {#if item.kind === 'missing'}
              <p class="what">
                <LucideIcon name="triangle-alert" size={13} color="#ff9500" />
                <span><b>{item.name}</b> is no longer in ~/.ssh/config{item.lastFile ? ` (it was in ${item.lastFile})` : ''}.</span>
              </p>
              {#if item.renamedTo}
                <p class="sub">
                  <b>{item.renamedTo.name}</b> appeared with the same address, user and port: probably the same host, renamed.
                </p>
              {/if}
              <div class="choices">
                {#if item.renamedTo}
                  <button class="tk-btn tk-primary" disabled={busy} onclick={() => act(item, 'same', { other: item.renamedTo?.id })}
                    title="One host: {item.renamedTo.name} takes {item.name}'s settings, pin, tunnels and history">Same Host as {item.renamedTo.name}</button
                  >
                {/if}
                <button class="tk-btn" disabled={busy} onclick={() => act(item, 'keep')} title="Skein runs it with its fields; written nowhere"
                  >Keep in Skein Only</button
                >
                <button class="tk-btn" disabled={busy || !hosts.writes} title={hosts.writes ? 'Write its block into ~/.ssh/config.d/skein.conf' : offTitle}
                  onclick={() => planWrite(item, 'ssh_plan_write')}>Restore in ~/.ssh/config…</button
                >
                <button class="tk-btn" disabled={busy} onclick={() => act(item, 'remove')} title="Remove it from Skein (its history stays)">Remove</button>
              </div>
            {:else if item.kind === 'edited'}
              <p class="what">
                <LucideIcon name="file-pen" size={13} color="#ff9500" />
                <span><b>{item.name}</b>'s block was changed outside Skein ({item.file}:{item.line}).</span>
              </p>
              <table class="diffs">
                <thead><tr><th></th><th>In the file</th><th>Skein's</th></tr></thead>
                <tbody>
                  {#each differences(item.inFile, item.skein) as [label, a, b] (label)}
                    <tr><td>{label}</td><td class="tk-mono">{a}</td><td class="tk-mono">{b}</td></tr>
                  {/each}
                </tbody>
              </table>
              <div class="choices">
                <button class="tk-btn tk-primary" disabled={busy} onclick={() => act(item, 'useFile')}>Use the File's</button>
                <button class="tk-btn" disabled={busy || !hosts.writes} title={hosts.writes ? '' : offTitle} onclick={() => planWrite(item, 'ssh_plan_put_back')}
                  >Put Skein's Back…</button
                >
              </div>
            {:else}
              <p class="what">
                <LucideIcon name="copy" size={13} color="#ff9500" />
                <span>A block in {item.file}:{item.line} has the name of Skein's own <b>{item.name}</b>.</span>
              </p>
              <table class="diffs">
                <thead><tr><th></th><th>The block</th><th>Skein's</th></tr></thead>
                <tbody>
                  {#each differences(item.inFile, item.skein) as [label, a, b] (label)}
                    <tr><td>{label}</td><td class="tk-mono">{a}</td><td class="tk-mono">{b}</td></tr>
                  {/each}
                </tbody>
              </table>
              <div class="choices">
                <button class="tk-btn tk-primary" disabled={busy} onclick={() => act(item, 'link')} title="One host, owned by the config from now on (Skein's look and history kept)"
                  >Link Them</button
                >
                <input class="rename" bind:value={names[item.id]} placeholder="{item.name}-2" spellcheck="false" autocomplete="off" aria-label="New name for Skein's {item.name}" />
                <button class="tk-btn" disabled={busy} onclick={() => act(item, 'rename', { name: (names[item.id] ?? '').trim() || `${item.name}-2` })}
                  >Rename Skein's</button
                >
              </div>
            {/if}
          </li>
        {/each}
      </ul>
      {#if error}<p class="error">{error}</p>{/if}
      <div class="tk-dialog-actions">
        <button type="button" class="tk-btn tk-dialog tk-primary" onclick={close}>Done</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .modal.tk-dialog-box {
    width: min(640px, calc(100% - 32px));
    max-height: calc(100% - 64px);
    display: flex;
    flex-direction: column;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 14px;
  }
  .intro,
  .done {
    margin: 0 0 8px;
    color: var(--text-secondary);
    font-size: 12px;
  }
  .done {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .items {
    flex: 1;
    min-height: 0;
    overflow: auto;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    padding: 10px 0;
    border-top: 1px solid var(--border-divider);
  }
  .what {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 0;
    font-size: 12px;
    color: var(--text-primary);
  }
  .what :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .sub {
    margin: 4px 0 0 19px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 8px 0 0 19px;
  }
  .rename {
    width: 120px;
    height: 22px;
    padding: 0 6px;
    background: var(--bg-sidebar);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    font-family: var(--font-mono);
    font-size: 11px;
  }
  .diffs {
    margin: 6px 0 0 19px;
    border-collapse: collapse;
    font-size: 11px;
  }
  .diffs th {
    padding: 2px 12px 2px 0;
    text-align: left;
    font-weight: 500;
    color: var(--text-tertiary);
  }
  .diffs td {
    padding: 2px 12px 2px 0;
    color: var(--text-secondary);
  }
  .diff {
    max-height: 340px;
    overflow: auto;
    padding: 8px 10px;
    background: var(--bg-code);
    border: 1px solid var(--border-divider);
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.45;
  }
  .diff .add {
    color: var(--group-ok, #7fcf95);
  }
  .diff .del {
    color: var(--group-prod);
  }
  .diff .file {
    color: var(--text-tertiary);
    font-weight: 600;
  }
  .error {
    margin: 6px 0 0;
    color: var(--group-prod);
  }
</style>
