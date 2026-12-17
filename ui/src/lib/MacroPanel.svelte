<script lang="ts">
  /**
   * The macro list (SKEIN-30, docs/next/snippets.md; "Snippets" until 2026-12-17): every macro as
   * a searchable library beside the terminal, in the Files panel's place, opened from the button
   * at the right of a pane's macro bar or ⌘⇧S. The focused tab's macros first; a click runs one there,
   * ⌥-click (Alt-click) types it without the final Enter, Edit opens it in Settings › Macros.
   * Macros for other hosts are listed, folded, to find and edit; they do not run here.
   * Under them the aliases (SKEIN-49): those that expand in this tab, the others folded; a click
   * types the expansion, + adds one for every session or this host, Edit opens their table.
   */
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { Segmented } from '@krosis/theme-kit/svelte';
  import { onMount, tick } from 'svelte';
  import Icon from './Icon.svelte';
  import LucideIcon from './LucideIcon.svelte';
  import { iconNode } from './lucide.svelte';
  import { showKeys } from './macros';
  import type { AliasData, MacroFile } from './macroEdit';
  import type { Platform } from './platform';
  import {
    aliasLibrary,
    aliasTypeText,
    library,
    newAliasProblem,
    preview,
    search,
    searchAliases,
    sendsSecret,
    typeRefusal,
    withNewAlias,
    type AliasSnippet,
    type Snippet,
  } from './snippets';

  let {
    here,
    hereAliases,
    aliasHost,
    tabLabel,
    os,
    mod,
    onrun,
    ontype,
    ontypetext,
    onedit,
    oneditaliases,
    onnew,
    onclose,
  }: {
    /** The names of the macros that apply to the focused tab (empty: no tab). */
    here: string[];
    /** The aliases that expand in the focused tab (empty: no tab). */
    hereAliases: AliasData[];
    /** The host "this host only" names in aliases.toml, or null (no tab). */
    aliasHost: string | null;
    /** The focused tab, in words ("prod-db-1", "Local shell"), or null. */
    tabLabel: string | null;
    os: Platform;
    mod: string;
    onrun: (name: string) => void;
    /** Types it into the focused tab; resolves to why not, or null. */
    ontype: (s: Snippet) => Promise<string | null>;
    /** Types text into the focused tab (an alias's expansion); why not, or null. */
    ontypetext: (text: string) => string | null;
    onedit: (file: string) => void;
    /** Settings › Macros › Aliases. */
    oneditaliases: () => void;
    onnew: () => void;
    onclose: () => void;
  } = $props();

  let files = $state<MacroFile[]>([]);
  let aliases = $state<AliasData[]>([]);
  let aliasWarnings = $state<string[]>([]);
  let query = $state('');
  let note = $state('');
  let othersOpen = $state(false);
  let aliasOthersOpen = $state(false);

  async function load() {
    try {
      const list = await invoke<{ files: MacroFile[]; aliases: AliasData[]; aliasWarnings: string[] }>('macros_list');
      files = list.files;
      aliases = list.aliases;
      aliasWarnings = list.aliasWarnings;
    } catch (e) {
      note = String(e);
    }
  }
  onMount(() => {
    void load();
    const un = listen('hosts-changed', () => void load());
    return () => void un.then((f) => f());
  });

  const all = $derived(library(files, here));
  const shown = $derived(search(all, query));
  const mine = $derived(shown.filter((s) => s.here));
  const others = $derived(shown.filter((s) => !s.here));
  // A search opens the others: what was looked for may be there.
  const othersShown = $derived(othersOpen || (query.trim() !== '' && mine.length === 0));

  async function press(e: MouseEvent, s: Snippet) {
    note = '';
    if (e.altKey) {
      const why = await ontype(s);
      if (why) note = why;
      return;
    }
    if (!s.here) {
      note = `${s.macro.name} is for ${s.where}, not this tab: Edit it to change where it applies.`;
      return;
    }
    onrun(s.macro.name);
  }

  async function typeIt(s: Snippet) {
    note = '';
    const why = await ontype(s);
    if (why) note = why;
  }

  // ----- Aliases (SKEIN-49) -----

  const allAliases = $derived(aliasLibrary(aliases, hereAliases));
  const shownAliases = $derived(searchAliases(allAliases, query));
  const aliasMine = $derived(shownAliases.filter((a) => a.here));
  const aliasOthers = $derived(shownAliases.filter((a) => !a.here));
  const aliasOthersShown = $derived(aliasOthersOpen || (query.trim() !== '' && aliasMine.length === 0));
  const aliasKey = (a: AliasSnippet) => `${a.alias.name}\n${a.where}\n${a.alias.expansion}`;
  /** "this host" in words: a local shell's tab is `local`. */
  const hostWords = $derived(aliasHost === 'local' ? 'local shells' : aliasHost);

  function typeAlias(a: AliasSnippet) {
    note = '';
    const why = ontypetext(aliasTypeText(a.alias.expansion));
    if (why) note = why;
  }

  // Add: a word and what it expands to, for every session or this host only.
  let adding = $state(false);
  let newName = $state('');
  let newExpansion = $state('');
  let newScope = $state<'all' | 'host'>('all');
  let tried = $state(false);
  let saving = $state(false);
  let wordEl: HTMLInputElement | undefined = $state();
  const addHost = $derived(newScope === 'host' ? aliasHost : null);
  const addProblem = $derived(
    aliasWarnings.length
      ? 'aliases.toml has a problem Skein could not read past: fix it in Settings › Macros › Aliases first.'
      : newAliasProblem(newName, newExpansion, addHost, aliases),
  );
  // Shown once both fields hold something, or after Add was pressed.
  const shownProblem = $derived(addProblem && (tried || aliasWarnings.length > 0 || (newName.trim() !== '' && newExpansion.trim() !== '')) ? addProblem : null);

  async function startAdd() {
    note = '';
    adding = true;
    newName = '';
    newExpansion = '';
    newScope = 'all';
    tried = false;
    await tick();
    wordEl?.focus();
  }
  function cancelAdd() {
    adding = false;
  }
  async function addAlias() {
    if (addProblem) {
      tried = true;
      return;
    }
    saving = true;
    try {
      // The pane and this list follow the file through `hosts-changed`.
      await invoke('aliases_save', { aliases: withNewAlias(aliases, newName, newExpansion, addHost) });
      adding = false;
    } catch (e) {
      note = `The alias was not saved: ${e}`;
    } finally {
      saving = false;
    }
  }
  function formKeys(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      cancelAdd();
    }
  }

  const altKey = $derived(os === 'mac' ? '⌥' : 'Alt+');
  const closeKeys = $derived(mod === '⌘' ? '⌘⇧S' : 'Ctrl+Shift+Alt+S');
</script>

{#snippet row(s: Snippet)}
  {@const m = s.macro}
  {@const icon = m.icon && iconNode(m.icon) ? m.icon : null}
  {@const refusal = typeRefusal(m)}
  <li class="snippet" class:elsewhere={!s.here}>
    <button
      type="button"
      class="main"
      onclick={(e) => void press(e, s)}
      title={s.here ? `Run in this tab · ${altKey}click types it without Enter` : `For ${s.where}`}
    >
      <span class="line1">
        {#if icon}<LucideIcon name={icon} size={13} color={m.color ?? 'currentColor'} />{/if}
        <span class="name" style:color={icon ? null : (m.color ?? null)}>{m.name}</span>
        {#if sendsSecret(m)}<span class="lock" title="Sends a secret from the keychain"><Icon name="lock" size={11} /></span>{/if}
        <span class="grow"></span>
        {#if m.keys}<span class="keys">{showKeys(m.keys, os)}</span>{/if}
      </span>
      {#if m.description}<span class="desc">{m.description}</span>{/if}
      {#if preview(m)}<code class="send">{preview(m)}</code>{/if}
      {#if !s.here}<span class="where">{s.where}</span>{/if}
    </button>
    <span class="actions">
      <button
        type="button"
        class="tk-icon-btn tk-small"
        disabled={refusal !== null}
        onclick={() => void typeIt(s)}
        aria-label="Type {m.name} without Enter"
        title={refusal ?? `Type without Enter (${altKey}click)`}><Icon name="type" size={12} /></button
      >
      <button type="button" class="tk-icon-btn tk-small" onclick={() => onedit(s.file)} aria-label="Edit {m.name}" title="Edit in Settings › Macros"
        ><Icon name="edit" size={12} /></button
      >
    </span>
  </li>
{/snippet}

{#snippet aliasRow(a: AliasSnippet)}
  <li class="snippet alias" class:elsewhere={!a.here}>
    <button type="button" class="main" onclick={() => typeAlias(a)} title="Type {aliasTypeText(a.alias.expansion)} in this tab">
      <span class="line1">
        <span class="name mono">{a.alias.name}</span>
        <span class="arrow" aria-hidden="true">→</span>
        <code class="send">{a.alias.expansion}</code>
      </span>
      {#if !a.here}<span class="where">{a.where}</span>{/if}
    </button>
    <span class="actions">
      <button type="button" class="tk-icon-btn tk-small" onclick={oneditaliases} aria-label="Edit the aliases" title="Edit in Settings › Macros › Aliases"
        ><Icon name="edit" size={12} /></button
      >
    </span>
  </li>
{/snippet}

<aside class="snippets" aria-label="Macros">
  <header>
    <Icon name="library" size={13} />
    <span class="title">Macros</span>
    <span class="tab" title={tabLabel ?? ''}>{tabLabel ?? ''}</span>
    <span class="grow"></span>
    <button class="tk-icon-btn tk-small" onclick={onnew} aria-label="New macro" title="New macro"><Icon name="plus" size={12} /></button>
    <button class="tk-icon-btn tk-small" onclick={onclose} aria-label="Close the macro list" title="Close ({closeKeys})"><Icon name="close" size={12} /></button>
  </header>

  <div class="search">
    <input
      bind:value={query}
      placeholder="Find a macro or alias: name, command, keys…"
      spellcheck="false"
      aria-label="Find a macro or alias"
      onkeydown={(e) => {
        if (e.key === 'Escape') query = '';
      }}
    />
  </div>

  {#if note}
    <p class="note" role="status">
      {note}
      <button class="tk-icon-btn tk-small" onclick={() => (note = '')} aria-label="Dismiss"><Icon name="close" size={10} /></button>
    </p>
  {/if}

  <div class="list">
    {#if !files.some((f) => f.macro)}
      <h3 class="group">Macros</h3>
      <p class="empty">No macros yet. <button type="button" class="link" onclick={onnew}>New macro…</button></p>
    {:else}
      <h3 class="group">{tabLabel ? `Macros for ${tabLabel}` : 'Macros for this tab'}</h3>
      <ul>
        {#each mine as s (s.file)}
          {@render row(s)}
        {:else}
          <li class="empty">{query.trim() ? 'Nothing here matches.' : 'No macro applies to this tab.'}</li>
        {/each}
      </ul>
      {#if others.length}
        <button type="button" class="group fold" onclick={() => (othersOpen = !othersOpen)} aria-expanded={othersShown}>
          <span class="chev" class:open={othersShown}><Icon name="right" size={11} /></span>
          Other hosts <span class="count">{others.length}</span>
        </button>
        {#if othersShown}
          <ul>
            {#each others as s (s.file)}
              {@render row(s)}
            {/each}
          </ul>
        {/if}
      {/if}
    {/if}

    <h3 class="group with-action">
      Aliases
      <span class="grow"></span>
      <button type="button" class="tk-icon-btn tk-small" onclick={() => void startAdd()} disabled={adding} aria-label="Add an alias" title="Add an alias"
        ><Icon name="plus" size={12} /></button
      >
    </h3>
    {#if adding}
      <form
        class="add"
        aria-label="Add an alias"
        onsubmit={(e) => {
          e.preventDefault();
          void addAlias();
        }}
        onkeydown={formKeys}
      >
        <div class="fields">
          <input bind:this={wordEl} bind:value={newName} class="mono word" placeholder="lls" aria-label="Word" spellcheck="false" autocomplete="off" />
          <span class="arrow" aria-hidden="true">→</span>
          <input bind:value={newExpansion} class="mono" placeholder="ls -lathr" aria-label="Expands to" spellcheck="false" autocomplete="off" />
        </div>
        {#if aliasHost}
          <Segmented
            label="Where it expands"
            bind:value={newScope}
            options={[
              { value: 'all', label: 'Every session' },
              { value: 'host', label: 'This host' },
            ]}
          />
        {/if}
        <p class="hint">
          {addHost ? `Only in sessions on ${hostWords}.` : 'In every session, on every host and in local shells.'} Typed at the start of a line, it expands when you
          press Enter.
        </p>
        {#if shownProblem}<p class="problem" role="alert">{shownProblem}</p>{/if}
        <div class="add-actions">
          <button type="button" class="tk-btn" onclick={cancelAdd}>Cancel</button>
          <button type="submit" class="tk-btn tk-primary" disabled={saving}>Add</button>
        </div>
      </form>
    {/if}
    <ul>
      {#each aliasMine as a (aliasKey(a))}
        {@render aliasRow(a)}
      {:else}
        {#if !adding}
          <li class="empty">
            {#if query.trim() && aliases.length}
              No alias here matches.
            {:else if aliases.length}
              No alias expands in this tab.
            {:else}
              No aliases yet: a word you type at the start of a line, expanded when you press Enter, such as
              <code>lls</code> → <code>ls -lathr</code>.
            {/if}
            <button type="button" class="link" onclick={() => void startAdd()}>Add alias…</button>
          </li>
        {/if}
      {/each}
    </ul>
    {#if aliasOthers.length}
      <button type="button" class="group fold" onclick={() => (aliasOthersOpen = !aliasOthersOpen)} aria-expanded={aliasOthersShown}>
        <span class="chev" class:open={aliasOthersShown}><Icon name="right" size={11} /></span>
        Other hosts <span class="count">{aliasOthers.length}</span>
      </button>
      {#if aliasOthersShown}
        <ul>
          {#each aliasOthers as a (aliasKey(a))}
            {@render aliasRow(a)}
          {/each}
        </ul>
      {/if}
    {/if}
  </div>

  <p class="foot">Click runs a macro, types an alias · {altKey}click types a macro without Enter</p>
</aside>

<style>
  /* As the Files panel: the sidebar's surface on the right, a divider on its left. */
  .snippets {
    position: relative;
    flex: none;
    width: 340px;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-sidebar);
    border-left: 1px solid var(--border-divider);
    font-size: 12px;
  }
  header {
    flex: none;
    height: var(--bar-height);
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 6px 0 10px;
    border-bottom: 1px solid var(--border-divider);
    color: var(--text-secondary);
  }
  .title {
    color: var(--text-primary);
  }
  .tab {
    color: var(--text-tertiary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .grow {
    flex: 1;
  }
  .search {
    flex: none;
    padding: 6px 8px 4px;
  }
  .search input {
    box-sizing: border-box;
    width: 100%;
    height: 24px;
    padding: 0 8px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font: inherit;
  }
  .note {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 2px 8px 4px;
    padding: 4px 4px 4px 8px;
    background: var(--bg-raised);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    color: var(--text-secondary);
  }
  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 4px 6px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .group {
    display: flex;
    align-items: center;
    gap: 4px;
    margin: 8px 6px 4px;
    color: var(--text-tertiary);
    font-size: 11px;
    font-weight: 600;
  }
  .fold {
    width: calc(100% - 12px);
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-tertiary);
    cursor: pointer;
  }
  .chev {
    display: inline-flex;
    transition: transform var(--motion-fast, 120ms) ease;
  }
  .chev.open {
    transform: rotate(90deg);
  }
  .count {
    font-weight: 400;
  }
  .snippet {
    position: relative;
    border-radius: 5px;
  }
  .snippet:hover {
    background: var(--bg-item-hover);
  }
  .main {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 5px 56px 5px 8px;
    border: 0;
    background: none;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .elsewhere .main {
    cursor: default;
  }
  .elsewhere .name {
    color: var(--text-secondary);
  }
  .line1 {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .lock {
    display: inline-flex;
    color: var(--text-tertiary);
  }
  .keys {
    flex: none;
    color: var(--text-tertiary);
    font-size: 11px;
  }
  .desc {
    color: var(--text-secondary);
  }
  .send {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-tertiary);
    font-family: var(--font-mono);
    font-size: 11px;
  }
  .where {
    color: var(--text-tertiary);
    font-size: 11px;
  }
  .actions {
    position: absolute;
    top: 4px;
    right: 4px;
    display: none;
    gap: 2px;
  }
  .snippet:hover .actions,
  .snippet:focus-within .actions {
    display: inline-flex;
  }
  .empty {
    margin: 6px 8px;
    color: var(--text-tertiary);
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-line, var(--accent));
    font: inherit;
    cursor: pointer;
  }
  /* Aliases (SKEIN-49). */
  .group.with-action {
    margin: 10px 2px 2px 6px;
  }
  .mono {
    font-family: var(--font-mono);
  }
  .arrow {
    flex: none;
    color: var(--text-tertiary);
  }
  .alias .main,
  .alias.elsewhere .main {
    cursor: pointer;
  }
  .alias .line1 .send {
    flex: 1 1 auto;
    min-width: 0;
  }
  .alias .name {
    flex: none;
    max-width: 40%;
  }
  .add {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 2px 4px 6px;
    padding: 8px;
    background: var(--bg-raised);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
  }
  .fields {
    display: flex;
    align-items: center;
    gap: 5px;
  }
  .fields input {
    box-sizing: border-box;
    flex: 1 1 auto;
    min-width: 0;
    height: 24px;
    padding: 0 8px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font-size: 11px;
  }
  .fields input.word {
    flex: 0 0 76px;
  }
  .hint {
    margin: 0;
    color: var(--text-tertiary);
    font-size: 11px;
  }
  .problem {
    margin: 0;
    color: var(--danger);
    font-size: 11px;
  }
  .add-actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
  .empty code {
    font-family: var(--font-mono);
    font-size: 11px;
  }
  .foot {
    flex: none;
    margin: 0;
    padding: 5px 10px;
    border-top: 1px solid var(--border-divider);
    color: var(--text-tertiary);
    font-size: 11px;
  }
</style>
