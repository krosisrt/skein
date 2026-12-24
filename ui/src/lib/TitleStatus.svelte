<script lang="ts">
  /**
   * The title bar's two sides (SKEIN-44; SKEIN-65, docs/search-field/PLAN.md): at the left the
   * warn label and the host (a light for the connection, user@host), at the right what needs you
   * elsewhere in the window. Between them, in the middle of the window, the search field: this
   * file says how wide it may be (`field`), because it knows what the sides need. When the bar is
   * narrow it is trimmed one step at a time (titleBar.ts BAR_LADDER), by the widths of its pieces
   * drawn off screen, so it never flickers. The folder and the running command are in StatusBar.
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
    BAR_LADDER,
    counts,
    pickBar,
    readableOn,
    whoOf,
    type BarMenu,
    type BarRoom,
    type BarWidths,
    type FieldWidth,
    type TitleMode,
  } from './titleBar';

  let {
    tab,
    all,
    tunnels,
    update = null,
    mode,
    field = $bindable(),
    onmenu,
  }: {
    tab: Tab | null;
    all: Tab[];
    tunnels: TunnelInfo[];
    /** A new version the daily check found (SKEIN-57), until it is installed or put off. */
    update?: string | null;
    mode: TitleMode;
    /** The search field's width at rest; 0: the magnifier among the actions instead. */
    field: FieldWidth;
    /** A piece was clicked: its menu opens under it. */
    onmenu: (kind: BarMenu, at: { x: number; y: number }) => void;
  } = $props();

  /** The gaps the CSS below draws: between pieces on the left, between the chips, and at least
   *  this between the two sides, and beside the field. */
  const GAP = 8;
  const BETWEEN = 12;
  /** The magnifier's button and its gap (theme-kit's .tk-icon-btn in .tk-bar-actions). */
  const MAGNIFIER = 30;

  // ----- What it shows -----

  const session = $derived(mode === 'full' || mode === 'session');
  const windowWide = $derived(mode === 'full' || mode === 'window');

  const who = $derived(tab ? (tab.kind === 'ssh' && tab.target ? whoOf(tab.target, tab.user ?? '') : { user: '', host: tab.title }) : null);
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
  /** The name alone, at the left: no tab, or the window's side has nothing to say. */
  const nameOnly = $derived(mode === 'name' || !tab || (mode === 'window' && !right));

  // ----- Trimming -----

  let el: HTMLElement | undefined = $state();
  let measureEl: HTMLElement | undefined = $state();
  let widths = $state<BarWidths | null>(null);
  let room = $state<BarRoom | null>(null);
  let step = $state(0);
  const L = $derived(BAR_LADDER[step]);
  /** The chips' three forms as BarChips measured them. */
  let chipW = $state<BarChipsWidths>({ full: 0, compact: 0, merged: 0 });

  /** The bar and what its two ends take, read together: the magnifier's room is taken out as it
   *  is on screen at that moment, so its coming and going does not change the answer. */
  $effect(() => {
    const bar = el?.closest('.tk-topbar');
    if (!el || !bar) return;
    const middle = el;
    const read = () => {
      const b = bar.getBoundingClientRect();
      const m = middle.getBoundingClientRect();
      const shown = bar.querySelector('.magnifier') ? MAGNIFIER : 0;
      room = { width: b.width, left: m.left - b.left, right: b.right - m.right - shown, magnifier: MAGNIFIER };
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(bar);
    ro.observe(middle);
    return () => ro.disconnect();
  });
  /** The pieces, measured again whenever one of them changes. */
  $effect(() => {
    void [who?.user, who?.host, warn?.label, tab?.title, mode, light];
    if (!measureEl) return;
    const from = measureEl;
    const m = (k: string) => (from.querySelector(`[data-m="${k}"]`) as HTMLElement | null)?.getBoundingClientRect().width ?? 0;
    const host = nameOnly ? m('name') : m('host');
    widths = {
      pill: m('pill'),
      host,
      user: nameOnly ? 0 : Math.max(0, m('hostUser') - host),
      chips: right && !nameOnly ? { ...chipW } : { full: 0, compact: 0, merged: 0 },
      gap: GAP,
      between: BETWEEN,
    };
  });
  $effect(() => {
    if (!widths || !room || room.width <= 0) return;
    const s = pickBar(widths, room, untrack(() => step));
    if (s !== untrack(() => step)) step = s;
    field = BAR_LADDER[s].field;
  });

  function open(kind: BarMenu, e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    onmenu(kind, { x: r.left, y: r.bottom + 4 });
  }
  /** A chip was clicked: its own menu, or every kind's for the merged chip. */
  function openChips(kinds: string[], at: { x: number; y: number }) {
    onmenu(kinds.length === 1 ? (kinds[0] as BarMenu) : 'problems', at);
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

{#snippet chipIcon(ch: BarChip)}<Icon name={ch.icon as ChipIcon} size={11} />{/snippet}

<div class="title-status" bind:this={el}>
  {#if nameOnly}
    <span class="name">{tab?.title ?? 'Skein'}</span>
  {:else}
    {#if session}
      <div class="left">
        {#if warn && L.pill}<span class="pill" style:background={warn.colour ?? 'var(--danger)'} style:color={readableOn(warn.colour)}>{warn.label}</span>{/if}
        {@render hostPiece(L.user)}
      </div>
    {/if}
    {#if right}
      <div class="right">
        <BarChips chips={shown} icon={chipIcon} form={L.chips} onopen={openChips} onmeasure={(w) => (chipW = w)} />
      </div>
    {/if}
  {/if}

  <!-- Every form of every piece, drawn where nobody sees it, to measure. -->
  <div class="measure" aria-hidden="true" inert bind:this={measureEl}>
    {#if nameOnly}
      <span class="m" data-m="name">{tab?.title ?? 'Skein'}</span>
    {:else if session}
      {#if warn}<span class="m pill" data-m="pill">{warn.label}</span>{/if}
      <span class="m" data-m="host">{@render hostPiece(false)}</span>
      <span class="m" data-m="hostUser">{@render hostPiece(true)}</span>
    {/if}
  </div>
</div>

<style>
  .title-status {
    position: relative;
    display: flex;
    flex: 1 1 0;
    align-items: center;
    gap: 12px; /* BETWEEN */
    min-width: 0;
    height: 100%;
    overflow: hidden;
    font-size: 12px;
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
  /* The session's name alone (mode "name", or nothing open), where the host is otherwise. */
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
  .who:hover {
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

  @keyframes pulse {
    to {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .light.starting {
      animation: none;
    }
  }
</style>
