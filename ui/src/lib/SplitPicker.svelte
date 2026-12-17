<script lang="ts">
  /**
   * What goes beside the focused pane, and where (SKEIN-9): the same host again, an open terminal
   * (moved here, still connected), a host or a local shell. Opened by the toolbar's split buttons
   * and the pane menu. The field filters; arrows and Enter choose.
   */
  import { tick } from 'svelte';
  import { hosts, type Host } from './hosts.svelte';
  import { hostScore } from './palette';
  import type { Tab } from './tabs.svelte';

  let {
    side = $bindable(),
    from,
    open,
    onsame,
    onmove,
    onhost,
    onlocal,
    onclose,
  }: {
    side: 'right' | 'down';
    /** The pane being split. */
    from: Tab;
    /** The terminals in other tabs. */
    open: Tab[];
    onsame: () => void;
    onmove: (key: number) => void;
    onhost: (h: Host) => void;
    onlocal: () => void;
    onclose: (refocus: boolean) => void;
  } = $props();

  interface Item {
    id: string;
    section: '' | 'Open terminals: move here' | 'New session';
    label: string;
    detail: string;
    color: string | null;
    run: () => void;
  }

  let query = $state('');
  let selected = $state(0);
  let input: HTMLInputElement | undefined = $state();
  let list: HTMLElement | undefined = $state();

  const items = $derived.by((): Item[] => {
    const q = query.trim();
    const has = (text: string) => text.toLowerCase().includes(q.toLowerCase());
    const out: Item[] = [];
    const again = from.kind === 'ssh' ? `${from.target} again` : 'Local shell again';
    if (has(again)) out.push({ id: 'same', section: '', label: again, detail: '', color: from.color, run: onsame });
    for (const t of open) {
      if (!has(t.title) && !has(t.target ?? '')) continue;
      const detail = t.state === 'running' ? 'stays connected' : t.state === 'idle' ? 'not connected yet' : t.state;
      out.push({ id: `t:${t.key}`, section: 'Open terminals: move here', label: t.title, detail, color: t.color, run: () => onmove(t.key) });
    }
    if (from.kind !== 'local' && has('Local shell'))
      out.push({ id: 'local', section: 'New session', label: 'Local shell', detail: '', color: null, run: onlocal });
    const found: { h: Host; score: number }[] = [];
    for (const h of hosts.list.hosts) {
      const m = hostScore(q, { name: h.alias, others: [h.title ?? '', h.hostName ?? '', ...h.aliases, h.group ?? ''].filter(Boolean) });
      if (m) found.push({ h, score: m.score });
    }
    if (q) found.sort((a, b) => b.score - a.score);
    for (const { h } of found) {
      out.push({ id: `h:${h.alias}`, section: 'New session', label: h.title ?? h.alias, detail: h.group ?? '', color: h.tabColor, run: () => onhost(h) });
    }
    return out;
  });

  $effect(() => {
    void query;
    selected = 0;
  });
  $effect(() => {
    void tick().then(() => input?.focus());
  });

  function choose(item: Item | undefined) {
    if (!item) return;
    item.run();
    onclose(false);
  }

  function select(i: number) {
    selected = Math.max(0, Math.min(i, items.length - 1));
    void tick().then(() => list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' }));
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') select(selected + 1);
    else if (e.key === 'ArrowUp') select(selected - 1);
    else if (e.key === 'Enter') choose(items[selected]);
    else if (e.key === 'Escape') onclose(true);
    else if (e.key === 'Tab') side = side === 'right' ? 'down' : 'right';
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  function onFocusOut(e: FocusEvent) {
    if (!(e.currentTarget as HTMLElement).contains(e.relatedTarget as globalThis.Node | null)) onclose(false);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<!-- A press in the picker leaves the keys in its field (losing them closes it) and does not reach
     the top bar, which would drag the window. -->
<div
  class="picker tk-popover"
  onfocusout={onFocusOut}
  onmousedown={(e) => {
    e.stopPropagation();
    if (e.target !== input) e.preventDefault();
  }}
>
  <div class="sides" role="group" aria-label="Where">
    <button tabindex="-1" class:on={side === 'right'} aria-pressed={side === 'right'} onclick={() => (side = 'right')}>Right</button>
    <button tabindex="-1" class:on={side === 'down'} aria-pressed={side === 'down'} onclick={() => (side = 'down')}>Below</button>
  </div>
  <input
    bind:this={input}
    bind:value={query}
    onkeydown={onKey}
    placeholder="Terminal or host (Tab: right or below)"
    aria-label="Terminal or host to put {side === 'right' ? 'to the right' : 'below'}"
    aria-controls="split-list"
    spellcheck="false"
    autocomplete="off"
  />
  <ul id="split-list" role="listbox" aria-label="Terminals and hosts" bind:this={list}>
    {#each items as item, i (item.id)}
      {#if item.section && item.section !== items[i - 1]?.section}<li class="section" role="presentation">{item.section}</li>{/if}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <li role="option" aria-selected={i === selected} class="item tk-list-row" class:tk-selected={i === selected} onmousemove={() => (selected = i)} onclick={() => choose(item)}>
        <span class="dot" style:background={item.color ?? 'var(--text-tertiary)'}></span>
        <span class="label">{item.label}</span>
        <span class="detail">{item.detail}</span>
      </li>
    {:else}
      <li class="section" role="presentation">Nothing matches.</li>
    {/each}
  </ul>
</div>

<style>
  .picker {
    position: absolute;
    top: 30px;
    right: 0;
    z-index: 26;
    width: 300px;
    /* theme-kit's .tk-popover draws it, .tk-list-row its rows (STYLE.md, Dialogs and popovers). */
    padding: 6px;
  }
  .sides {
    display: flex;
    gap: 4px;
  }
  .sides button {
    flex: 1;
    min-height: 24px;
    background: transparent;
    color: var(--text-secondary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font: inherit;
    font-size: 12px;
  }
  .sides button.on {
    background: var(--accent);
    color: var(--on-accent);
    border-color: var(--accent);
  }
  input {
    width: 100%;
    height: 26px;
    margin: 6px 0 4px;
    padding: 0 8px;
    box-sizing: border-box;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    outline: none;
    font: inherit;
    font-size: 12px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: min(420px, 60vh);
    overflow-y: auto;
  }
  .section {
    padding: 6px 8px 2px;
    font-size: 11px;
    color: var(--text-tertiary);
  }
  .item {
    color: var(--text-primary);
    cursor: default;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 4px;
    flex-shrink: 0;
  }
  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .detail {
    max-width: 45%;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-size: 11px;
    color: var(--text-tertiary);
  }
</style>
