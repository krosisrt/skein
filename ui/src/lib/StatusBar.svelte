<script lang="ts">
  /**
   * The status bar: the focused pane's session, under the panes (DESIGN §2a). Since SKEIN-65
   * (docs/search-field/PLAN.md) it also holds the shell's folder and the running command, which
   * were in the title bar. When it is narrow it is trimmed one step at a time (titleBar.ts
   * STATUS_LADDER), by the widths of its pieces drawn off screen, so it never flickers.
   */
  import { untrack } from 'svelte';
  import { routeLine } from './hosts.svelte';
  import type { Tab } from './tabs.svelte';
  import { STATUS_LADDER, elapsed, pathForms, pickStatus, stateText, tildePath, whoOf, type BarMenu, type StatusWidths } from './titleBar';

  let {
    tab,
    who,
    label,
    filesText = null,
    onmenu,
    onfiles,
  }: {
    tab: Tab;
    /** What it is connected to, in words: `ssh web1`, `local shell`. */
    who: string;
    /** How it stands: `connected`. */
    label: string;
    /** A Files or replay tab has no session: its own words instead. */
    filesText?: string | null;
    /** The running command was clicked: its menu opens above it. */
    onmenu: (kind: BarMenu, at: { x: number; y: number; up: boolean }) => void;
    /** The folder was clicked: the Files panel, or the file manager for a local tab. */
    onfiles: () => void;
  } = $props();

  /** The gap and the side padding the CSS below draws. */
  const GAP = 16;
  const PADDING = 24;
  /** The least the log's path is worth showing at: its last few characters. */
  const LOG_MIN = 60;

  /** The clock for the running command's time: it ticks only while a command runs. */
  let now = $state(Date.now());
  $effect(() => {
    if (!tab.running) return;
    now = Date.now();
    const id = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(id);
  });

  const session = $derived(filesText === null);
  const text = $derived(stateText(who, label, tab.endText));
  const user = $derived(tab.user || (tab.kind === 'ssh' && tab.target ? whoOf(tab.target).user : ''));
  const fullPath = $derived(session && tab.remoteCwd ? tildePath(tab.remoteCwd, user) : null);
  const path = $derived(fullPath ? pathForms(fullPath) : null);
  /** A command shows once it has run 2 s: an `ls` does not flash in the bar. */
  const cmd = $derived(
    session && tab.running && now - tab.running.since >= 2000 ? { text: tab.running.command, time: elapsed(now - tab.running.since) } : null,
  );
  /** The way there (SKEIN-26): you → bastion-1 → prod-db-1. */
  const hops = $derived(tab.kind === 'ssh' && tab.route?.length ? ['you', ...tab.route, tab.target ?? ''] : null);
  const log = $derived(!!(tab.logPath || tab.logError));
  const size = $derived(session ? `${tab.cols}×${tab.rows}` : null);

  let avail = $state(0);
  let measureEl: HTMLElement | undefined = $state();
  let widths = $state<StatusWidths | null>(null);
  let step = $state(0);
  const L = $derived(STATUS_LADDER[step]);

  /** The pieces, measured again whenever one of them changes. */
  $effect(() => {
    void [text, path?.join('\n'), cmd?.text, cmd?.time, hops?.join('\n'), size];
    if (!measureEl) return;
    const el = measureEl;
    const m = (k: string) => (el.querySelector(`[data-m="${k}"]`) as HTMLElement | null)?.getBoundingClientRect().width ?? 0;
    widths = {
      state: m('state'),
      path: { full: m('pathFull'), middle: m('pathMiddle'), last: m('pathLast') },
      cmd: { full: m('cmdFull'), time: m('cmdTime') },
      route: m('route'),
      log: log ? LOG_MIN : 0,
      size: m('size'),
      gap: GAP,
    };
  });
  $effect(() => {
    const w = widths;
    const a = avail - PADDING;
    if (!w || a <= 0) return;
    const s = pickStatus(w, a, untrack(() => step));
    if (s !== untrack(() => step)) step = s;
  });

  function openCommand(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    onmenu('command', { x: r.left, y: r.top - 4, up: true });
  }
</script>

{#snippet statePiece()}
  <span class="st st-{tab.state}" title="{who}: {tab.endText ?? label}"><span class="dot" aria-hidden="true"></span>{text}</span>
{/snippet}

{#snippet pathPiece(words: string)}
  <button class="piece folder" title="{fullPath}: {tab.kind === 'local' ? 'show the folder' : 'show in Files'}" onclick={onfiles}>{words}</button>
{/snippet}

{#snippet cmdPiece(withText: boolean)}
  <button class="piece cmd" title="{cmd?.text || 'A command'}: running {cmd?.time}" onclick={openCommand}>
    <span class="spin" aria-hidden="true"></span>
    {#if withText && cmd?.text}<span class="cmd-text">{cmd.text}</span><span class="dim">·</span>{/if}
    <span>{cmd?.time}</span>
  </button>
{/snippet}

{#snippet routePiece()}
  <span class="route" title={routeLine(tab.route ?? [], tab.target ?? '')}>
    {#each hops ?? [] as hop, i (i)}{#if i}<span class="dim">{' → '}</span>{/if}{hop}{/each}
  </span>
{/snippet}

<footer class="status-bar" bind:clientWidth={avail}>
  {#if filesText !== null}
    <span class="st st-files">{#if tab.kind === 'files'}<span class="dot" aria-hidden="true"></span>{/if}{filesText}</span>
  {:else}
    {@render statePiece()}
    {#if path}{@render pathPiece(L.path === 'full' ? path[0] : L.path === 'middle' ? path[1] : path[2])}{/if}
    {#if cmd && L.cmd !== 'none'}{@render cmdPiece(L.cmd === 'full')}{/if}
    {#if hops && L.route}{@render routePiece()}{/if}
  {/if}
  {#if tab.logFailed}
    <span class="log not-logged" title="{tab.logError} ({tab.logPath})">log stopped: {tab.logError}</span>
  {:else if tab.logPath}
    <span class="log" title={tab.logPath}><bdi>logged · {tab.logPath}</bdi></span>
  {:else if tab.logError}
    <span class="log not-logged" title={tab.logError}>not logged: {tab.logError}</span>
  {:else}
    <span class="log"></span>
  {/if}
  {#if size}<span class="size">{size}</span>{/if}

  {#if session}
    <!-- Every form of every piece, drawn where nobody sees it, to measure. -->
    <div class="measure" aria-hidden="true" inert bind:this={measureEl}>
      <span class="m" data-m="state">{@render statePiece()}</span>
      {#if path}
        <span class="m" data-m="pathFull">{@render pathPiece(path[0])}</span>
        <span class="m" data-m="pathMiddle">{@render pathPiece(path[1])}</span>
        <span class="m" data-m="pathLast">{@render pathPiece(path[2])}</span>
      {/if}
      {#if cmd}
        <span class="m" data-m="cmdFull">{@render cmdPiece(true)}</span>
        <span class="m" data-m="cmdTime">{@render cmdPiece(false)}</span>
      {/if}
      {#if hops}<span class="m" data-m="route">{@render routePiece()}</span>{/if}
      <span class="m size" data-m="size">{size}</span>
    </div>
  {/if}
</footer>

<style>
  /* A bar under the terminal: theme-kit's --bar-height, border included (STYLE.md, Bars). */
  .status-bar {
    position: relative;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 16px; /* GAP */
    height: var(--bar-height);
    min-height: var(--bar-height);
    padding: 0 12px; /* PADDING */
    overflow: hidden;
    background: var(--bg-toolbar);
    border-top: 1px solid var(--border-divider);
    font-size: 11px;
    color: var(--text-tertiary);
    white-space: nowrap;
  }
  /* Past the last step a long reason for the end is cut first, then the folder. */
  .st {
    flex: 0 100 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .st-running,
  .st-files {
    color: var(--text-secondary);
  }
  /* The title bar light's size and green. */
  .dot {
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    background: currentColor;
    vertical-align: 1px;
  }
  .st-running .dot {
    background: #34c759;
  }
  .st-disconnected,
  .st-failed {
    color: var(--group-staging);
  }

  /* What can be clicked: the bar's text a step stronger, its box in the gaps around it. */
  .piece {
    display: inline-flex;
    flex: 0 1 auto;
    align-items: center;
    gap: 6px;
    min-width: 0;
    height: 20px;
    margin: 0 -5px;
    padding: 0 5px;
    border: 0;
    border-radius: var(--radius-sm, 4px);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-variant-numeric: tabular-nums;
  }
  .piece:hover {
    background: var(--bg-item-hover);
  }
  .piece:focus-visible {
    outline: var(--focus-ring);
    outline-offset: -1px;
  }
  .folder {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .cmd-text {
    min-width: 0;
    max-width: 32ch;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .dim {
    color: var(--text-tertiary);
  }
  .spin {
    box-sizing: border-box;
    flex: none;
    width: 7px;
    height: 7px;
    border: 1.5px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin 1s linear infinite;
  }
  .route {
    flex: none;
    color: var(--text-secondary);
  }
  .log {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    /* Keep the file name visible: ellipsis at the start of a long path. */
    direction: rtl;
    text-align: left;
  }
  .not-logged {
    direction: ltr;
    color: var(--group-staging);
  }
  .size {
    flex: none;
    color: var(--text-tertiary);
    font-variant-numeric: tabular-nums;
  }

  .measure {
    position: absolute;
    top: 0;
    left: 0;
    display: flex;
    width: max-content;
    visibility: hidden;
    pointer-events: none;
  }
  .m {
    display: inline-flex;
    flex: none;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spin {
      animation: none;
    }
  }
</style>
