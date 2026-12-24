<script lang="ts">
  /**
   * One folder of the host list: its icon and colour, and what its colour does for every session in
   * it (DESIGN §5). Kept in `[group."<name>"]` of hosts.toml; a value set here wins over the
   * heading's `#: group` line, which is never written.
   */
  import { invoke } from '@tauri-apps/api/core';
  import { MORE_COLOURS } from '@krosis/theme-kit';
  import { ColourSwatch } from '@krosis/theme-kit/svelte';
  import IconPicker from './IconPicker.svelte';
  import LucideIcon from './LucideIcon.svelte';
  import { hosts } from './hosts.svelte';
  import { TINTS } from './theme';

  let { name, onclose }: { name: string; onclose: () => void } = $props();

  const SUGGESTED = ['folder', 'server', 'box', 'monitor', 'cpu', 'router', 'database', 'cloud', 'globe', 'shield', 'house', 'building', 'map-pin', 'flask-conical'];

  const look = $derived(hosts.folder(name));
  const colour = $derived(look?.color ?? null);
  const ownColour = $derived(colour !== (look?.configColor ?? null) ? colour : null);
  const ownIcon = $derived((look?.icon ?? null) !== (look?.configIcon ?? null));
  const count = $derived(hosts.list.hosts.filter((h) => h.group === name).length);
  const tint = $derived(look?.tint ? String(look.tint) : '');

  let error = $state('');
  async function set(key: string, value: unknown) {
    try {
      await invoke('group_setting_set', { group: look?.group ?? name, key, value });
      error = '';
      await hosts.load();
    } catch (e) {
      error = String(e);
    }
  }
</script>

<aside class="drawer tk-info-panel tk-over tk-edge-right" aria-label="Folder {name}">
  <header>
    <div>
      <h2>
        {#if look?.icon || colour}<LucideIcon name={look?.icon ?? 'folder'} size={14} color={colour ?? 'currentColor'} />{/if}
        {name}
      </h2>
      <p class="sub">Folder · {count === 1 ? '1 host' : `${count} hosts`}</p>
    </div>
    <button class="tk-icon-btn" onclick={onclose} title="Close" aria-label="Close"><LucideIcon name="x" size={14} /></button>
  </header>

  {#if error}<p class="tk-info-msg tk-error">{error}</p>{/if}

  <h3>Look</h3>
  <div class="field">
    <span>Colour</span>
    <ColourSwatch
      label="Folder colour"
      value={ownColour}
      more={MORE_COLOURS}
      defaultLabel="Default"
      defaultNote={look?.configColor ? "the ssh config's colour" : 'no colour'}
      onchange={(v) => set('folder_color', v)}
    />
  </div>
  <div class="field">
    <span>Icon</span>
    <IconPicker value={look?.icon ?? ''} suggested={SUGGESTED} onpick={(icon) => set('folder_icon', icon)} />
    {#if ownIcon}
      <button class="link" onclick={() => set('folder_icon', null)}>{look?.configIcon ? "Use the ssh config's icon" : 'No icon'}</button>
    {/if}
  </div>

  <h3>Its sessions</h3>
  <label class="field">
    <span>Terminal tint</span>
    <select value={tint} disabled={!colour} onchange={(e) => set('terminal_tint', e.currentTarget.value ? Number(e.currentTarget.value) : null)}>
      {#each TINTS as t (t.value)}<option value={t.value}>{t.label}</option>{/each}
      {#if tint && !TINTS.some((t) => t.value === tint)}<option value={tint}>{Math.round(Number(tint) * 100)} %</option>{/if}
    </select>
    <span class="hint">
      {colour ? 'The background leans towards the folder’s colour.' : 'Choose a colour first: the background leans towards it.'}
    </span>
  </label>
  <label class="check">
    <input type="checkbox" checked={look?.warn ?? false} onchange={(e) => set('warn', e.currentTarget.checked ? true : null)} />
    <span>Warn in the title bar: it takes the folder’s colour and shows its name</span>
  </label>

  <p class="hint foot">
    A host with a tab colour of its own uses that instead. Kept in Skein’s hosts.toml, never in ~/.ssh/config.
  </p>
</aside>

<style>
  /* Where Host settings opens, and as wide (HostInfo). */
  .drawer.tk-info-panel {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 8;
    width: min(400px, 92%);
    overflow-y: auto;
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }
  h2 {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  h3 {
    margin: 18px 0 6px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-tertiary);
    text-transform: uppercase;
    letter-spacing: 0.08em;
  }
  .sub,
  .hint {
    margin: 2px 0 0;
    color: var(--text-tertiary);
    font-size: 11px;
  }
  .foot {
    margin-top: 18px;
  }
  .field {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 4px;
    margin-bottom: 12px;
    color: var(--text-tertiary);
  }
  .field > :global(.tk-swatch-field) {
    align-self: flex-start;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  select {
    height: 26px;
    padding: 0 6px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm, 4px);
  }
  .link {
    align-self: flex-start;
    padding: 0;
    background: none;
    border: none;
    color: var(--text-tertiary);
    text-decoration: underline;
    font-size: 12px;
  }
</style>
