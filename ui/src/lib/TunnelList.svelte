<script lang="ts">
  /**
   * The Tunnels section of the sidebar (SKEIN-23; owner, 2026-12-13: a panel of their own, every
   * host's tunnels in one place), under Pinned. A row starts or stops its tunnel; its ⋯ (or a
   * right click) has Copy Address, Edit, Delete. Folded or open is remembered, as Pinned.
   * A keep-up tunnel waiting for its next try says when (SKEIN-29); small marks after the name
   * say it starts with Skein (▸) and is kept up (↻).
   */
  import { fadeMotion, heightMotion } from '@krosis/theme-kit/svelte';
  import Icon from './Icon.svelte';
  import { onMount } from 'svelte';
  import { isOn, tunnels, waitWords, type TunnelInfo } from './tunnels.svelte';
  import { addFoldPart, foldEntries, type MenuItem } from './sidebarFold';

  let {
    onmenu,
    onadd,
    onheadingmenu,
  }: {
    /** A tunnel's menu, at a point in the window. */
    onmenu: (t: TunnelInfo, x: number, y: number) => void;
    onadd: () => void;
    /** The heading's menu (SKEIN-36): its Expand and Collapse, the sidebar's added by the list. */
    onheadingmenu?: (e: MouseEvent, own: MenuItem[]) => void;
  } = $props();

  const SHUT = 'skein.tunnelsCollapsed';
  let shut = $state(readShut());
  function readShut(): boolean {
    try {
      return localStorage.getItem(SHUT) === '1';
    } catch {
      return false;
    }
  }
  function setShut(v: boolean) {
    shut = v;
    try {
      localStorage.setItem(SHUT, shut ? '1' : '0');
    } catch {
      /* not kept: fine */
    }
  }
  const toggle = () => setShut(!shut);

  // A section, as Pinned (SKEIN-36): Expand All opens it, Collapse All leaves it as it is.
  onMount(() =>
    addFoldPart('tunnels', {
      canExpand: () => shut && tunnels.list.length > 0,
      canCollapse: () => false,
      expandAll: () => setShut(false),
      collapseAll: () => {},
    }),
  );

  const running = $derived(tunnels.list.filter((t) => t.state === 'running').length);

  function flip(t: TunnelInfo) {
    const go = isOn(t) ? tunnels.stop(t) : tunnels.start(t);
    void go.catch((e) => console.warn(`tunnel ${t.name}: ${e}`));
  }

  const STATE_WORDS: Record<TunnelInfo['state'], string> = {
    stopped: 'Stopped: click to start',
    starting: 'Starting (a login may be asked): click to stop',
    running: 'Running: click to stop',
    reconnecting: 'Connection lost, trying again: click to stop',
    failed: 'Failed: click to try again',
  };

  const AT_START = 'Starts when Skein starts';
  const KEEP_UP = 'Kept up: reconnects when the connection drops';

  function tip(t: TunnelInfo): string {
    const marks = [t.at_start ? AT_START : '', t.keep_up ? KEEP_UP : ''].filter(Boolean).join('; ');
    const last = t.error ? (t.state === 'reconnecting' ? `Last try: ${t.error}` : t.error) : '';
    return [`${t.describe}, through ${t.host}`, marks, STATE_WORDS[t.state], last].filter(Boolean).join('\n');
  }

  // The countdown of a tunnel waiting for its next try, ticking only while one waits.
  let now = $state(Date.now());
  const waiting = $derived(tunnels.list.some((t) => t.state === 'reconnecting'));
  $effect(() => {
    if (!waiting) return;
    now = Date.now();
    const id = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(id);
  });

  function menu(e: MouseEvent, t: TunnelInfo) {
    e.preventDefault();
    onmenu(t, e.clientX, e.clientY);
  }
</script>

{#if tunnels.list.length || tunnels.problem}
  <section aria-label="Tunnels">
    <button
      class="tk-side-heading"
      onclick={toggle}
      oncontextmenu={(e) => onheadingmenu?.(e, foldEntries({ expand: shut, collapse: !shut }, () => setShut(false), () => setShut(true)))}
      aria-expanded={!shut}
    >
      <span class="tk-chev" class:tk-open={!shut}>›</span>
      <span class="gname">Tunnels</span>
      {#if running}<span class="tk-badge" title="{running} running" transition:fadeMotion>{running} on</span>{/if}
    </button>
    {#if !shut}
      <div class="group-hosts" transition:heightMotion>
        {#if tunnels.problem}<p class="problem">{tunnels.problem}</p>{/if}
        {#each tunnels.list as t (`${t.host}\n${t.name}`)}
          <div class="tk-side-row tunnel" title={tip(t)} oncontextmenu={(e) => menu(e, t)} role="listitem">
            <button class="main" onclick={() => flip(t)} aria-label="{t.name} on {t.host}: {STATE_WORDS[t.state]}">
              <span class="state {t.state}" aria-hidden="true"></span>
              <span class="name">{t.name}</span>
              {#if t.at_start}<span class="mark" title={AT_START}><Icon name="play" size={9} /></span>{/if}
              {#if t.keep_up}<span class="mark" title={KEEP_UP}><Icon name="refresh" size={9} /></span>{/if}
              <span class="host">{t.host}</span>
            </button>
            <button class="info" onclick={(e) => onmenu(t, e.clientX, e.clientY)} aria-label="More for {t.name}" title="More"><Icon name="more" size={13} /></button>
          </div>
          {#if t.state === 'failed' && t.error}<p class="error">{t.error}</p>{/if}
          {#if t.state === 'reconnecting'}<p class="wait">{waitWords(t, now)}</p>{/if}
        {/each}
        <button class="tk-side-row add" onclick={onadd}><Icon name="plus" size={12} /> New tunnel…</button>
      </div>
    {/if}
  </section>
{/if}

<style>
  .tunnel {
    display: flex;
    align-items: center;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: default;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mark {
    flex: none;
    display: grid;
    place-items: center;
    margin-left: -3px;
    color: var(--text-tertiary);
  }
  .host {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-tertiary);
    font-size: 11px;
  }
  /* Where it stands: hollow stopped, amber starting, green running, red failed. Green and amber
     are macOS's system colours, as theme-kit's banner amber (no status token in theme-kit; the
     accent may be grey, Slate, so it cannot say "running": the Mac look). */
  .state {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    box-sizing: border-box;
    border: 1.5px solid var(--text-tertiary);
  }
  .state.starting {
    border-color: #ff9500;
    background: #ff9500;
    animation: pulse 1s ease-in-out infinite alternate;
  }
  .state.running {
    border-color: #34c759;
    background: #34c759;
  }
  /* Waiting for a new try: an amber ring, still (it is not doing anything yet). */
  .state.reconnecting {
    border-color: #ff9500;
  }
  .state.failed {
    border-color: var(--danger);
    background: var(--danger);
  }
  @keyframes pulse {
    to {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .state.starting {
      animation: none;
    }
  }
  .info {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: none;
    color: var(--text-tertiary);
    opacity: 0;
  }
  .tunnel:hover .info,
  .info:focus-visible {
    opacity: 1;
  }
  .info:hover {
    color: var(--text-primary);
    background: var(--pane-tint, rgb(128 128 128 / 0.12));
  }
  .wait {
    margin: 0 8px 4px 22px;
    font-size: 11px;
    line-height: 1.35;
    color: var(--text-secondary);
  }
  .error,
  .problem {
    margin: 0 8px 4px 22px;
    font-size: 11px;
    line-height: 1.35;
    color: var(--danger);
    overflow-wrap: anywhere;
  }
  /* Its width is theme-kit's row's (the list's less its 4 px margins): a width of 100% on top
     of those margins made the sidebar scroll sideways by 8 px (the Mac look, 2026-12-14). */
  .add {
    display: flex;
    align-items: center;
    gap: 6px;
    border: none;
    background: none;
    font: inherit;
    font-size: 12px;
    color: var(--text-tertiary);
    text-align: left;
  }
  .add:hover {
    color: var(--text-primary);
  }
</style>
