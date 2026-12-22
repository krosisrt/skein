<script lang="ts">
  /**
   * The title bar's middle (SKEIN-44, docs/mockups/TitleBar.html): where you are (user@host with
   * a light for the connection, then the folder), what runs there and for how long, and at the
   * right what needs you elsewhere in the window. When the bar is too narrow it is trimmed one
   * step at a time (titleBar.ts LADDER), by the widths of its pieces drawn off screen, so the
   * bar never flickers while the window is resized.
   *
   * The chips are theme-kit's (BarChips, 0.8.6; STYLE.md "Top bar"), shared with Kairo; this file
   * says what they are and picks their form by the ladder. The warn label and the bar's tint are
   * Skein's own (STYLE.md "Where the apps differ": Kairo has no host groups).
   */
  import type { BarChip, BarChipsWidths } from '@krosis/theme-kit';
  import { BarChips } from '@krosis/theme-kit/svelte';
  import { untrack } from 'svelte';
  import Icon from './Icon.svelte';
  import type { Tab } from './tabs.svelte';
  import type { TunnelInfo } from './tunnels.svelte';
  import {
    LADDER,
    counts,
    elapsed,
    pathForms,
    pickStep,
    readableOn,
    tildePath,
    whoOf,
    type BarMenu,
    type Layout,
    type TitleMode,
    type Widths,
  } from './titleBar';

  let {
    tab,
    all,
    tunnels,
    update = null,
    mode,
    onmenu,
    onfiles,
  }: {
    tab: Tab | null;
    all: Tab[];
    tunnels: TunnelInfo[];
    /** A new version the daily check found (SKEIN-57), until it is installed or put off. */
    update?: string | null;
    mode: TitleMode;
    /** A piece was clicked: its menu opens under it. */
    onmenu: (kind: BarMenu, at: { x: number; y: number }) => void;
    /** The folder was clicked: the Files panel. */
    onfiles: () => void;
  } = $props();

  /** The gaps the CSS below draws: between pieces on the left, between the chips, and at least
   *  this between the two sides. */
  const GAP = 8;
  const BETWEEN = 16;

  // ----- What it shows -----

  /** The clock for the running command's time: it ticks only while a command runs. */
  let now = $state(Date.now());
  $effect(() => {
    if (!tab?.running) return;
    now = Date.now();
    const id = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(id);
  });

  const session = $derived(mode === 'full' || mode === 'session');
  const windowWide = $derived(mode === 'full' || mode === 'window');

  const who = $derived(tab ? (tab.kind === 'ssh' && tab.target ? whoOf(tab.target, tab.user ?? '') : { user: '', host: tab.title }) : null);
  const fullPath = $derived(tab?.remoteCwd ? tildePath(tab.remoteCwd, who?.user || tab.user || '') : null);
  const path = $derived(fullPath ? pathForms(fullPath) : null);
  /** A command shows once it has run 2 s: an `ls` does not flash in the bar. */
  const cmd = $derived(
    tab?.running && now - tab.running.since >= 2000 ? { text: tab.running.command, time: elapsed(now - tab.running.since) } : null,
  );
  const light = $derived(
    tab?.state === 'running' ? 'up' : tab?.state === 'starting' ? 'starting' : tab?.state === 'disconnected' || tab?.state === 'failed' ? 'down' : 'off',
  );
  const lightWords: Record<string, string> = { up: 'connected', starting: 'connecting', down: 'disconnected', off: 'closed' };
  const warn = $derived(tab?.warn?.label ? tab.warn : null);

  const c = $derived(counts(all, tunnels));
  /** The chips' icons, Skein's names for Icon. */
  type ChipIcon = 'unplug' | 'bell' | 'tunnel' | 'terminal' | 'update';
  /** A new version of Skein (SKEIN-57, as Kairo's chip): accent; narrow, the version alone (a
   *  number "1" would say nothing). It opens the update dialog. */
  const updateChip = $derived<BarChip | null>(
    update ? { kind: 'update', icon: 'update', tone: 'accent', full: `Update ${update}`, short: update, title: `Skein ${update} is available` } : null,
  );
  /** Something needs you: a chip for each kind (`kind` is the BarMenu it opens), the update's
   *  after the window's own. Otherwise a quiet count, from two sessions on. */
  const chips = $derived.by(() => {
    const out: BarChip[] = [];
    if (c.problems === 0) {
      if (updateChip) out.push(updateChip);
      if (c.sessions >= 2)
        out.push({ kind: 'sessions', icon: 'terminal', tone: 'quiet', full: `${c.sessions} sessions`, short: String(c.sessions), title: `${c.sessions} sessions in this window` });
      return out;
    }
    const names = (ts: Tab[]) => ts.map((t) => t.title).join(', ');
    if (c.down.length)
      out.push({ kind: 'down', icon: 'unplug', tone: 'amber', full: `${c.down.length} disconnected`, short: String(c.down.length), title: `Disconnected: ${names(c.down)}`, count: c.down.length });
    if (c.notices.length) {
      const n = c.notices.length;
      out.push({ kind: 'notices', icon: 'bell', tone: 'accent', full: `${n} ${n === 1 ? 'notice' : 'notices'}`, short: String(n), title: `Not seen yet: ${names(c.notices)}`, count: n });
    }
    if (c.tunnels.problems.length) {
      const { up, wanted, problems } = c.tunnels;
      out.push({
        kind: 'tunnels',
        icon: 'tunnel',
        tone: 'amber',
        full: `tunnels ${up}/${wanted}`,
        short: `${up}/${wanted}`,
        title: `Tunnels: ${up} of ${wanted} up. ${problems.map((t) => `${t.name} ${t.state === 'failed' ? 'failed' : 'reconnecting'}`).join(', ')}`,
        count: problems.length,
      });
    }
    if (updateChip) out.push(updateChip);
    return out;
  });
  /** The window's chips where the mode shows them; the update's in "session" mode too, where it
   *  is the only one (SKEIN-57). */
  const shown = $derived(windowWide ? chips : updateChip && mode === 'session' ? [updateChip] : []);
  const right = $derived(shown.length > 0);
  /** Nothing of the session to show (no tab), or the window's side has nothing to say. */
  const nameOnly = $derived(mode === 'name' || !tab || (mode === 'window' && !right));

  // ----- Trimming -----

  let avail = $state(0);
  let measureEl: HTMLElement | undefined = $state();
  let widths = $state<Widths | null>(null);
  let step = $state(0);
  const L = $derived(LADDER[step]);
  /** The chips' three forms as BarChips measured them. */
  let chipW = $state<BarChipsWidths>({ full: 0, compact: 0, merged: 0 });

  /** The pieces, measured again whenever one of them changes. */
  $effect(() => {
    void [who?.user, who?.host, path?.join('\n'), cmd?.text, cmd?.time, warn?.label, mode, light];
    if (!measureEl) return;
    const el = measureEl;
    const m = (k: string) => (el.querySelector(`[data-m="${k}"]`) as HTMLElement | null)?.getBoundingClientRect().width ?? 0;
    const host = session ? m('host') : 0;
    widths = {
      pill: session ? m('pill') : 0,
      host,
      user: session ? Math.max(0, m('hostUser') - host) : 0,
      path: session ? { full: m('pathFull'), middle: m('pathMiddle'), last: m('pathLast') } : { full: 0, middle: 0, last: 0 },
      cmd: session ? { full: m('cmdFull'), time: m('cmdTime') } : { full: 0, time: 0 },
      chips: right ? { ...chipW } : { full: 0, compact: 0, merged: 0 },
      gap: GAP,
      between: BETWEEN,
    };
  });
  $effect(() => {
    const w = widths;
    const a = avail;
    if (!w || a <= 0) return;
    const s = pickStep(w, a, untrack(() => step));
    if (s !== untrack(() => step)) step = s;
  });

  function open(kind: BarMenu, e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    onmenu(kind, { x: r.left, y: r.bottom + 4 });
  }
  /** A chip was clicked: its own menu, or every kind's for the merged chip. */
  function openChips(kinds: string[], at: { x: number; y: number }) {
    onmenu(kinds.length === 1 ? (kinds[0] as BarMenu) : 'problems', at);
  }
  /** The folder as a step of the ladder shows it. */
  function folderText(form: Layout['path']): string {
    if (!path) return '';
    return form === 'full' ? path[0] : form === 'middle' ? path[1] : path[2];
  }
</script>

{#snippet hostPiece(withUser: boolean)}
  <button
    class="who"
    title="{who?.user ? `${who.user}@` : ''}{who?.host}: {lightWords[light]}"
    aria-label="{who?.user ? `${who.user}@` : ''}{who?.host}, {lightWords[light]}: menu"
    onclick={(e) => open('host', e)}
  >
    <span class="mark" style:background={tab?.color ?? null}></span>
    <span class="light {light}"></span>
    <span class="host-name">{#if withUser && who?.user}<span class="user">{who.user}@</span>{/if}{who?.host}</span>
  </button>
{/snippet}

{#snippet pathPiece(text: string)}
  <span class="path">
    <span class="sep" aria-hidden="true">›</span>
    <button class="folder" title="{fullPath}: {tab?.kind === 'local' ? 'show the folder' : 'show in Files'}" onclick={onfiles}>{text}</button>
  </span>
{/snippet}

{#snippet cmdPiece(withText: boolean)}
  <button class="tk-bar-chip cmd" title="{cmd?.text || 'A command'}: running {cmd?.time}" onclick={(e) => open('command', e)}>
    <span class="spin" aria-hidden="true"></span>
    {#if withText && cmd?.text}<span class="cmd-text">{cmd.text}</span><span class="dim">·</span>{/if}
    <span>{cmd?.time}</span>
  </button>
{/snippet}

{#snippet chipIcon(ch: BarChip)}<Icon name={ch.icon as ChipIcon} size={11} />{/snippet}

<div class="title-status" class:centre={nameOnly || !session} bind:clientWidth={avail}>
  {#if nameOnly}
    <span class="name">{tab?.title ?? 'Skein'}</span>
  {:else}
    {#if session}
      <div class="left">
        {#if warn && L.pill}<span class="pill" style:background={warn.colour ?? 'var(--danger)'} style:color={readableOn(warn.colour)}>{warn.label}</span>{/if}
        {@render hostPiece(L.user)}
        {#if path && L.path !== 'none'}{@render pathPiece(folderText(L.path))}{/if}
        {#if cmd && L.cmd !== 'none'}{@render cmdPiece(L.cmd === 'full')}{/if}
      </div>
    {/if}
    {#if right}
      <div class="right">
        <BarChips chips={shown} icon={chipIcon} form={L.chips} onopen={openChips} onmeasure={(w) => (chipW = w)} />
      </div>
    {/if}

    <!-- Every form of every piece, drawn where nobody sees it, to measure. -->
    <div class="measure" aria-hidden="true" inert bind:this={measureEl}>
      {#if session}
        {#if warn}<span class="m pill" data-m="pill">{warn.label}</span>{/if}
        <span class="m" data-m="host">{@render hostPiece(false)}</span>
        <span class="m" data-m="hostUser">{@render hostPiece(true)}</span>
        {#if path}
          <span class="m" data-m="pathFull">{@render pathPiece(path[0])}</span>
          <span class="m" data-m="pathMiddle">{@render pathPiece(path[1])}</span>
          <span class="m" data-m="pathLast">{@render pathPiece(path[2])}</span>
        {/if}
        {#if cmd}
          <span class="m" data-m="cmdFull">{@render cmdPiece(true)}</span>
          <span class="m" data-m="cmdTime">{@render cmdPiece(false)}</span>
        {/if}
      {/if}
    </div>
  {/if}
</div>

<style>
  .title-status {
    position: relative;
    display: flex;
    flex: 1 1 0;
    align-items: center;
    gap: 16px; /* BETWEEN */
    min-width: 0;
    height: 100%;
    overflow: hidden;
    font-size: 12px;
  }
  .title-status.centre {
    justify-content: center;
  }
  .left {
    display: flex;
    flex: 0 1 auto;
    align-items: center;
    gap: 8px; /* GAP */
    min-width: 0;
  }
  .right {
    display: flex;
    flex: none;
    align-items: center;
    margin-left: auto;
  }
  .centre .right {
    margin-left: 0;
  }
  /* The session's name alone, as the bar showed it before (mode "name", or nothing open). */
  .name {
    min-width: 0;
    overflow: hidden;
    color: var(--text-secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
    pointer-events: none;
  }

  .measure {
    position: absolute;
    top: 0;
    left: 0;
    display: flex;
    width: max-content;
    visibility: hidden;
    pointer-events: none;
    white-space: nowrap;
  }
  .m {
    display: inline-flex;
    flex: none;
    align-items: center;
  }

  button {
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    padding: 0;
  }
  button:focus-visible {
    outline: var(--focus-ring);
    outline-offset: -1px;
  }

  .who {
    display: inline-flex;
    flex: 0 1 auto;
    align-items: center;
    gap: 6px;
    min-width: 0;
    height: 22px;
    padding: 0 6px 0 4px;
    border-radius: var(--radius-sm, 4px);
    color: var(--text-primary);
    font-weight: 500;
    white-space: nowrap;
  }
  .who:hover,
  .folder:hover {
    background: var(--bg-item-hover);
  }
  .mark {
    flex: none;
    width: 3px;
    height: 12px;
    border-radius: 1px;
    background: var(--group-local);
  }
  .light {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-tertiary);
  }
  .light.up {
    background: #34c759; /* the host list's and the notices' green */
  }
  .light.starting,
  .light.down {
    background: var(--group-staging);
  }
  .light.starting {
    animation: pulse 0.9s ease-in-out infinite alternate;
  }
  .host-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .user {
    color: var(--text-secondary);
    font-weight: 400;
  }

  .path {
    display: inline-flex;
    flex: 0 1 auto;
    align-items: center;
    gap: 2px;
    min-width: 0;
  }
  .sep {
    color: var(--text-tertiary);
  }
  .folder {
    min-width: 0;
    height: 22px;
    padding: 0 4px;
    overflow: hidden;
    border-radius: var(--radius-sm, 4px);
    color: var(--text-secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* The running command: theme-kit's chip (.tk-bar-chip), in the accent at 20 %, and it gives
     way first when the bar is narrow. */
  .tk-bar-chip.cmd {
    flex: 0 1 auto;
    min-width: 0;
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    color: var(--text-primary);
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
    width: 8px;
    height: 8px;
    border: 1.5px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin 1s linear infinite;
  }
  .pill {
    flex: none;
    padding: 2px 7px;
    border-radius: var(--radius-sm, 4px);
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    white-space: nowrap;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @keyframes pulse {
    to {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spin,
    .light.starting {
      animation: none;
    }
  }
</style>
