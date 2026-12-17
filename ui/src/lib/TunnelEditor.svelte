<script lang="ts">
  /**
   * A tunnel's editor (SKEIN-23): a dialog over the window, theme-kit's dialog box. The backend
   * checks on Save (src/tunnels.rs); these are quick hints before.
   */
  import { onMount, tick } from 'svelte';
  import { fadeMotion, Segmented } from '@krosis/theme-kit/svelte';
  import { draftProblem, fromDraft, newDraft, toDraft, tunnels, type TunnelData, type TunnelDraft, type TunnelKind } from './tunnels.svelte';

  let {
    old,
    host = '',
    onclose,
  }: {
    /** The tunnel edited, or null for a new one. */
    old: TunnelData | null;
    /** A new tunnel's host (from the host's menu). */
    host?: string;
    onclose: () => void;
  } = $props();

  // A copy taken once: the dialog edits it, the list stays as it is until Save.
  // svelte-ignore state_referenced_locally
  let draft = $state<TunnelDraft>(old ? toDraft(old) : newDraft(host));
  let error = $state('');
  let first: HTMLInputElement | undefined = $state();
  let saving = $state(false);

  onMount(() => void tick().then(() => first?.focus()));

  const KIND_HELP: Record<TunnelKind, string> = {
    local: 'A port on this computer that leads, through the host, to an address the host can reach (ssh -L).',
    remote: 'A port on the host that leads back to an address this computer can reach (ssh -R).',
    socks: 'A SOCKS proxy on this computer: apps set to use it reach anything the host can (ssh -D).',
  };

  async function save() {
    const problem = draftProblem(draft);
    if (problem) {
      error = problem;
      return;
    }
    saving = true;
    try {
      await tunnels.save(fromDraft(draft), old);
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    }
  }
</script>

<svelte:window onkeydowncapture={onKey} />

<div class="modal-back tk-backdrop" in:fadeMotion={{ speed: 'slow' }} out:fadeMotion>
  <form
    class="modal tk-dialog-box"
    role="dialog"
    aria-modal="true"
    aria-labelledby="tunnel-title"
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
  >
    <h2 id="tunnel-title">{old ? 'Edit Tunnel' : 'New Tunnel'}</h2>
    <div class="grid">
      <label for="t-host">Host</label>
      <input id="t-host" class="mono" bind:value={draft.host} bind:this={first} spellcheck="false" placeholder="alias or user@host" />
      <label for="t-name">Name</label>
      <input id="t-name" bind:value={draft.name} spellcheck="false" placeholder="e.g. postgres" />
      <span class="label">Kind</span>
      <Segmented
        label="Kind of tunnel"
        bind:value={draft.kind}
        options={[
          { value: 'local', label: 'Local' },
          { value: 'remote', label: 'Remote' },
          { value: 'socks', label: 'SOCKS' },
        ]}
      />
      <span></span>
      <p class="help">{KIND_HELP[draft.kind]}</p>
      <label for="t-port">{draft.kind === 'remote' ? 'Port on the host' : 'Port here'}</label>
      <input id="t-port" class="mono short" bind:value={draft.port} spellcheck="false" placeholder={draft.kind === 'socks' ? '1080' : '5432'} />
      {#if draft.kind !== 'socks'}
        <label for="t-to">Leads to</label>
        <input id="t-to" class="mono" bind:value={draft.to} spellcheck="false" placeholder="host:port" />
        <span></span>
        <p class="help">
          {draft.kind === 'local' ? 'As the host sees it: localhost is the host itself.' : 'As this computer sees it: localhost is this computer.'}
        </p>
      {/if}
      <!-- SKEIN-29 (docs/next/tunnels-next.md): both still stop when Skein quits. -->
      <span></span>
      <div class="boxes">
        <label><input type="checkbox" bind:checked={draft.atStart} /> Start when Skein starts</label>
        <label><input type="checkbox" bind:checked={draft.keepUp} /> Keep it up: reconnect when it drops</label>
      </div>
    </div>
    {#if error}<p class="error">{error}</p>{/if}
    <div class="tk-dialog-actions">
      <button class="tk-btn tk-dialog" type="button" onclick={onclose}>Cancel</button>
      <button type="submit" class="tk-btn tk-dialog tk-primary" disabled={saving}>Save</button>
    </div>
  </form>
</div>

<style>
  /* theme-kit places the backdrop (.tk-backdrop); over the window's own layers, as App's. */
  .modal-back {
    z-index: 1000;
  }
  .modal.tk-dialog-box {
    width: min(460px, calc(100% - 32px));
  }
  .grid {
    display: grid;
    grid-template-columns: 112px 1fr;
    gap: 8px 10px;
    align-items: center;
    margin: 4px 0 12px;
  }
  label,
  .label {
    font-size: 12px;
    color: var(--text-secondary);
  }
  /* Text fields only: theme-kit's controls.css draws the checkboxes (a background here hid
     their tick, the Mac look). */
  input:not([type='checkbox']) {
    height: 28px;
    padding: 0 8px;
    background: var(--bg-sidebar);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    font: inherit;
    font-size: 12px;
  }
  input::placeholder {
    color: var(--text-tertiary);
  }
  input.mono {
    font-family: var(--font-mono);
  }
  input.short {
    width: 120px;
  }
  .boxes {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 4px;
  }
  .boxes label {
    display: flex;
    align-items: center;
    color: var(--text-primary);
  }
  .help {
    margin: -2px 0 2px;
    font-size: 11px;
    line-height: 1.4;
    color: var(--text-tertiary);
  }
  .error {
    margin: 0 0 10px;
    font-size: 12px;
    color: var(--danger);
    overflow-wrap: anywhere;
  }
</style>
