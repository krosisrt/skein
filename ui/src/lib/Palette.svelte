<script lang="ts">
  /**
   * The ⌘K palette (DESIGN §2a): finds hosts (by name, address, group or alias), connects to
   * whatever is typed (`user@host:port`), and runs commands. Opens centred over the bar,
   * from the field at rest there or the magnifier (SKEIN-65), and moves nothing under it.
   */
  import { tick } from 'svelte';
  import { fadeMotion } from '@krosis/theme-kit/svelte';
  import Icon from './Icon.svelte';
  import LucideIcon from './LucideIcon.svelte';
  import { QUICK_CONNECT_AFTER, commandScore, hostScore, recentTargets } from './palette';
  import { hosts, type Host } from './hosts.svelte';
  import type { Command } from './palette';

  let {
    commands,
    mod,
    onhost,
    ondebug,
    ontarget,
    onclose,
  }: {
    commands: Command[];
    mod: string;
    /** `side`: beside the focused pane (⌘Enter, ⌘⇧Enter; Ctrl on Linux) instead of a new tab. */
    onhost: (h: Host, side: Side | null) => void;
    /** ⌥Enter on a host (Alt+Enter on Linux): Connect with Debug (SKEIN-17). */
    ondebug: (h: Host) => void;
    /** Connects to typed text; returns an error to show, or '' when it went ahead. */
    ontarget: (text: string, side: Side | null) => string;
    onclose: (refocus: boolean) => void;
  } = $props();

  type Side = 'right' | 'down';
  const besideKey = $derived(mod === '⌘' ? '⌘' : 'Ctrl+');

  type Item =
    | { kind: 'host'; host: Host; positions: number[]; field: number; recent?: boolean }
    | { kind: 'target'; text: string; recent?: boolean }
    | { kind: 'command'; command: Command };

  // Quick connect's recents (SKEIN-40), from the store's history.
  void hosts.loadRecents();
  const isHost = (t: string) => !!hosts.list.hosts.find((h) => h.alias === t);

  let query = $state('');
  let selected = $state(0);
  let error = $state('');
  let input: HTMLInputElement | undefined = $state();

  const MAX_HOSTS = 8;

  const items = $derived.by((): Item[] => {
    const q = query.trim();
    const scored: { item: Item; score: number }[] = [];
    for (const h of hosts.list.hosts) {
      const m = hostScore(q, { name: h.alias, others: [h.title ?? '', h.hostName ?? '', ...h.aliases, h.group ?? ''].filter(Boolean) });
      if (m) scored.push({ item: { kind: 'host', host: h, positions: m.positions, field: 0 }, score: m.score });
    }
    scored.sort((a, b) => b.score - a.score);
    const hostItems = scored.slice(0, MAX_HOSTS);
    for (const c of commands) {
      const score = commandScore(q, c.label);
      if (score !== null) hostItems.push({ item: { kind: 'command', command: c }, score });
    }
    hostItems.sort((a, b) => b.score - a.score);
    let ranked = hostItems.map((x) => x.item);
    // Recents: with nothing typed, the last ones opened first; a typed target that matches,
    // after the hosts.
    const recent: Item[] = recentTargets(hosts.recents, isHost, q).map((t): Item => {
      const h = hosts.list.hosts.find((x) => x.alias === t);
      return h ? { kind: 'host', host: h, positions: [], field: 0, recent: true } : { kind: 'target', text: t, recent: true };
    });
    if (!q) {
      const shown = new Set(recent.map((r) => (r.kind === 'host' ? r.host.alias : '')));
      ranked = [...recent, ...ranked.filter((r) => !(r.kind === 'host' && shown.has(r.host.alias)))];
    }
    let lead = ranked.findIndex((r) => r.kind !== 'host');
    if (lead < 0) lead = ranked.length;
    if (q) ranked.splice(lead, 0, ...recent);
    // Quick connect: after every real match (hosts, commands containing the query), before
    // scattered command matches; first when nothing matches.
    const exact = hosts.list.hosts.some((h) => h.alias === q || h.aliases.includes(q)) || recent.some((r) => r.kind === 'target' && r.text === q);
    if (!q || exact || /\s/.test(q)) return ranked;
    const target: Item = { kind: 'target', text: q };
    let at = hostItems.findIndex((x) => x.score < QUICK_CONNECT_AFTER);
    if (at < 0) at = ranked.length;
    else if (at >= lead) at += recent.length;
    return [...ranked.slice(0, at), target, ...ranked.slice(at)];
  });

  $effect(() => {
    void query;
    selected = 0;
    error = '';
  });

  /** Each opening starts empty, with the focus. Also when it opens again while it still fades out:
   *  Svelte then keeps this component, and what was typed (a password by mistake) with it. */
  function onOpen() {
    query = '';
    void tick().then(() => input?.focus());
  }
  $effect(() => {
    void tick().then(() => input?.focus());
  });

  function run(item: Item | undefined, side: Side | null = null) {
    if (!item) return;
    if (item.kind === 'host') {
      onhost(item.host, side);
      onclose(false);
    } else if (item.kind === 'target') {
      error = ontarget(item.text, side);
      if (!error) onclose(false);
    } else {
      onclose(true);
      if (side && item.command.beside) item.command.beside(side);
      else item.command.run();
    }
  }

  /** Where a press or Enter opens: ⌘ (Ctrl on Linux) right, with Shift below. */
  function sideOf(e: KeyboardEvent | MouseEvent): Side | null {
    const held = mod === '⌘' ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
    return held ? (e.shiftKey ? 'down' : 'right') : null;
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      selected = Math.min(selected + 1, items.length - 1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      selected = Math.max(selected - 1, 0);
    } else if (e.key === 'Enter' && e.altKey && !e.metaKey && !e.ctrlKey) {
      e.preventDefault();
      const item = items[selected];
      if (item?.kind === 'host') ondebug(item.host);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      run(items[selected], sideOf(e));
    } else if (e.key === 'Escape') {
      e.preventDefault();
      onclose(true);
    }
  }

  function onFocusOut(e: FocusEvent) {
    const box = e.currentTarget as HTMLElement;
    if (!box.contains(e.relatedTarget as Node | null)) onclose(false);
  }

  /** The name with matched characters marked. */
  function marked(text: string, positions: number[]): { ch: string; hit: boolean }[] {
    const set = new Set(positions);
    return [...text].map((ch, i) => ({ ch, hit: set.has(i) }));
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="palette tk-popover" onfocusout={onFocusOut} onintrostart={onOpen} transition:fadeMotion|global>
  <div class="field" class:error={!!error}>
    <Icon name="search" size={14} />
    <input
      class="tk-popover-field"
      bind:this={input}
      bind:value={query}
      onkeydown={onKey}
      placeholder="Host, user@host:port, or a command"
      aria-label="Connect or run a command"
      aria-controls="palette-list"
      spellcheck="false"
      autocomplete="off"
    />
    <span class="key">{mod}K</span>
  </div>
  {#if error}
    <p class="error-text" role="alert">{error}</p>
  {/if}
  {#if items.length > 0}
    <ul id="palette-list" role="listbox" aria-label="Results">
      {#each items as item, i (item.kind === 'host' ? 'h:' + item.host.alias : item.kind === 'target' ? 't:' + item.text : 'c:' + item.command.id)}
        <li
          role="option"
          aria-selected={i === selected}
          class="tk-list-row"
          class:tk-selected={i === selected}
          onmousemove={() => (selected = i)}
          onmousedown={(e) => {
            e.preventDefault();
            run(item, sideOf(e));
          }}
        >
          {#if item.kind === 'host'}
            <!-- As the host list shows it (Mac check of c4ecea2): its icon, title and colours. -->
            {#if item.host.icon}
              <span class="picon"><LucideIcon name={item.host.icon} size={13} color={item.host.iconColor ?? item.host.tabColor ?? 'currentColor'} /></span>
            {:else}
              <span class="dot" style:background={item.host.tabColor ?? 'var(--text-tertiary)'}></span>
            {/if}
            <span class="label" style:color={i === selected ? null : item.host.textColor || null}>
              {#if item.host.title}{item.host.title}{:else}{#each marked(item.host.alias, item.positions) as c, j (j)}{#if c.hit}<b>{c.ch}</b>{:else}{c.ch}{/if}{/each}{/if}
            </span>
            <span class="detail">{item.host.title ? `${item.host.alias} · ` : ''}{item.host.user ? `${item.host.user}@` : ''}{item.host.hostName ?? ''}</span>
            <span class="tag">{item.recent ? 'recent' : (item.host.group ?? 'host')}</span>
          {:else if item.kind === 'target'}
            <span class="dot open"></span>
            <span class="label">Connect to <b>{item.text}</b></span>
            <span class="tag">{item.recent ? 'recent' : (/^(ftps?):\/\//i.exec(item.text)?.[1].toLowerCase() ?? 'ssh')}</span>
          {:else}
            <span class="dot cmd">›</span>
            <span class="label">{item.command.label}</span>
            {#if item.command.hint}<span class="tag">{item.command.hint}</span>{/if}
          {/if}
        </li>
      {/each}
    </ul>
    <p class="keys">Enter new tab · {besideKey}Enter right · {mod === '⌘' ? '⌘⇧' : 'Ctrl+Shift+'}Enter below · {mod === '⌘' ? '⌥' : 'Alt+'}Enter debug</p>
  {/if}
</div>

<style>
  .palette {
    position: absolute;
    top: 0;
    left: 50%;
    transform: translateX(-50%);
    z-index: 6;
    width: min(460px, 70vw);
    /* theme-kit's .tk-popover draws it (STYLE.md, Dialogs and popovers); the field runs edge to edge. */
    padding: 0;
    overflow: hidden;
  }
  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 10px;
    color: var(--text-tertiary);
    border-bottom: 1px solid var(--border-divider);
    font-size: 12px;
  }
  .field.error {
    box-shadow: inset 0 -2px 0 var(--group-prod);
  }
  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    background: transparent;
    border: none;
    outline: none;
    color: var(--text-primary);
    font: inherit;
  }
  input::placeholder {
    color: var(--text-tertiary);
  }
  .key {
    font-size: 11px;
    color: var(--text-tertiary);
  }
  .error-text {
    margin: 0;
    padding: 6px 10px;
    font-size: 11px;
    color: var(--text-primary);
    border-bottom: 1px solid var(--border-divider);
    background: color-mix(in srgb, var(--group-prod) 18%, transparent);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 4px;
    max-height: min(420px, 60vh);
    overflow-y: auto;
  }
  /* .tk-list-row: 26 px, 12 px; the selected row is the accent (STYLE.md). */
  li {
    color: var(--text-primary);
    cursor: default;
  }
  li.tk-selected .detail,
  li.tk-selected .tag,
  li.tk-selected .dot.cmd,
  li.tk-selected .picon {
    color: inherit;
    opacity: 0.85;
  }
  .picon {
    display: inline-flex;
    width: 13px;
    flex-shrink: 0;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 4px;
    flex-shrink: 0;
  }
  .dot.open {
    border: 1px solid var(--text-tertiary);
  }
  .dot.cmd {
    width: 8px;
    height: auto;
    color: var(--text-tertiary);
    text-align: center;
  }
  .label {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .label b {
    font-weight: 700;
    color: var(--text-primary);
  }
  .detail {
    flex: 1;
    min-width: 0;
    color: var(--text-tertiary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .keys {
    margin: 0;
    padding: 5px 12px;
    border-top: 1px solid var(--border-divider);
    font-size: 11px;
    color: var(--text-tertiary);
  }
  .tag {
    margin-left: auto;
    font-size: 11px;
    color: var(--text-tertiary);
    white-space: nowrap;
  }
</style>
