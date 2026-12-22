<script lang="ts">
  /** The host list from ~/.ssh/config (DESIGN §4, Main mockup): groups, patterns, local shell. */
  import { onMount } from 'svelte';
  import { groupHosts, hosts, NO_FOLDER, isMissing, kindIcon, kindTag, needsReview, runsHere, runsText, stateText, viaText, type Host } from './hosts.svelte';
  import LucideIcon from './LucideIcon.svelte';
  import Icon from './Icon.svelte';
  import { addDropZone, drag, fadeMotion, heightMotion } from '@krosis/theme-kit/svelte';
  import { listInsertionIndex } from '@krosis/theme-kit';
  import { layoutMotion } from './motion.svelte';
  import TunnelList from './TunnelList.svelte';
  import { tunnels, type TunnelInfo } from './tunnels.svelte';
  import { addFoldPart, foldEntries, withAll, type MenuItem } from './sidebarFold';

  let {
    open = true,
    mod = '⌘',
    version = '',
    sessions = 0,
    openCounts,
    onconnect,
    oninfo,
    onlocal,
    onadd,
    onreview,
    ondrag,
    onmenu,
    ontunnelmenu,
    onaddtunnel,
    onsidemenu,
    foldermenu,
    onmove,
  }: {
    /** Shown (⌘B). Shut, it slides to nothing and stays in the page, its scroll and groups kept
     *  (theme-kit `.tk-slide-x`, STYLE.md "Motion"). */
    open?: boolean;
    /** The shortcut key's name: ⌘ on macOS, Ctrl+ elsewhere. */
    mod?: string;
    /** The app's version, in the footer's tooltip. */
    version?: string;
    /** Open sessions (panes), for the footer's status line. */
    sessions?: number;
    /** Open tabs per host alias. */
    openCounts: Record<string, number>;
    onconnect: (host: Host) => void;
    oninfo: (host: Host) => void;
    onlocal: () => void;
    /** The footer's +: its menu (New SSH Host…, Quick Connect…, Sync…), under the button
     *  (SKEIN-40: always shown, writing on or off). */
    onadd: (x: number, y: number) => void;
    /** The banner's Review…: the sync's review sheet (SKEIN-40). */
    onreview?: () => void;
    /** A press on a host (null: Local shell): it may become a drag (SKEIN-9). */
    ondrag: (e: PointerEvent, host: Host | null) => void;
    /** A host's right-click menu (Connect, Pin / Unpin, Details), at a point in the window. */
    onmenu?: (host: Host, x: number, y: number) => void;
    /** A tunnel's menu (SKEIN-23), and New tunnel… in the Tunnels section. */
    ontunnelmenu: (t: TunnelInfo, x: number, y: number) => void;
    onaddtunnel: () => void;
    /** A menu of the sidebar's own (a heading, the space under the list: SKEIN-36), its
     *  entries ready, at a point in the window. */
    onsidemenu?: (items: MenuItem[], x: number, y: number) => void;
    /** A folder's own entries (New Host Here…, Rename…, Delete…: SKEIN-62); null: the space
     *  under the list. */
    foldermenu?: (folder: string | null) => MenuItem[];
    /** A host dropped on a folder (null: "Hosts"). */
    onmove?: (host: Host, folder: string | null) => void;
  } = $props();

  // ---------------------------------------------------------------------------
  // Pinned (theme-kit TK11, owner 2026-12-13): shortcuts at the top, each host staying in its
  // group too; hidden when empty, shown while a host is dragged so it can be dropped there.
  // ---------------------------------------------------------------------------
  const pinned = $derived(hosts.list.pinned);
  let pinnedEl = $state<HTMLElement | null>(null);
  /** A host is being dragged (theme-kit's drag): Pinned takes it. */
  const pinDrag = $derived(drag.source?.kind === 'host' && !!drag.source.data);
  /** The pointer is over Pinned with a host (theme-kit's drop zone, below). */
  const pinOver = $derived(pinDrag && !!pinnedEl && drag.zone?.el === pinnedEl);
  // Folded to its heading (owner, 2026-12-13; as Kairo's, oculus 83a2395): remembered on this
  // machine, a convenience as the groups' folding is. Folded, a host dropped on it goes last.
  const PINNED_SHUT = 'skein.pinnedCollapsed';
  let pinnedShut = $state(readPinnedShut());
  function readPinnedShut(): boolean {
    try {
      return localStorage.getItem(PINNED_SHUT) === '1';
    } catch {
      return false;
    }
  }
  function setPinnedShut(shut: boolean) {
    pinnedShut = shut;
    try {
      localStorage.setItem(PINNED_SHUT, pinnedShut ? '1' : '0');
    } catch {
      /* not kept */
    }
  }
  const togglePinned = () => setPinnedShut(!pinnedShut);
  /** Where a host dropped in Pinned at `y` goes. */
  function indexAt(y: number): number {
    if (pinnedShut) return pinned.length;
    const rows = [...(pinnedEl?.querySelectorAll<HTMLElement>('[data-pinned]') ?? [])].map((el) => el.getBoundingClientRect());
    return listInsertionIndex(y, rows);
  }
  const dropAt = $derived(pinOver ? indexAt(drag.y) : -1);
  // Pinned takes a dragged host through theme-kit's one drag (rc.5, addDropZone): dropped
  // there, it is pinned at that place, or moved there when already pinned.
  $effect(() => {
    const el = pinnedEl;
    if (!el) return;
    return addDropZone({
      el,
      check: (s) => (s.kind === 'host' && s.data ? { ok: true } : null),
      drop: (s, _x, y) => hosts.pin((s.data as Host).alias, indexAt(y)),
    });
  });

  /** A right press would select the word under the pointer in WebKit (the Mac look: "-" of lab-03). */
  function noWordSelect(e: MouseEvent) {
    if (e.button === 2 || (e.button === 0 && e.ctrlKey)) e.preventDefault();
  }

  function menu(e: MouseEvent, h: Host) {
    if (!onmenu) return;
    e.preventDefault();
    onmenu(h, e.clientX, e.clientY);
  }

  const groups = $derived.by(() => {
    const g = groupHosts(hosts.list.hosts, hosts.list.folders);
    // "Hosts" takes a host out of its folder: there to drop on while one is dragged.
    if (pinDrag && (drag.source?.data as Host).group !== null && !g.some((x) => x.name === NO_FOLDER)) g.unshift({ name: NO_FOLDER, hosts: [] });
    return g;
  });

  // ---------------------------------------------------------------------------
  // A host dragged onto a folder, anywhere over its heading or rows, moves there (SKEIN-62;
  // STYLE.md "Dropping on a group"). Pinned and the terminals take it as before.
  // ---------------------------------------------------------------------------
  let scrollEl = $state<HTMLElement | null>(null);
  function folderZone(el: HTMLElement, name: string) {
    const off = addDropZone({
      el,
      check: (s, _x, y) => {
        const h = s.kind === 'host' ? (s.data as Host | null) : null;
        const r = scrollEl?.getBoundingClientRect();
        // A part scrolled out of sight takes nothing.
        if (!h?.id || !r || y < r.top || y >= r.bottom) return null;
        return (h.group ?? NO_FOLDER) === name ? null : { ok: true };
      },
      drop: (s) => onmove?.(s.data as Host, name === NO_FOLDER ? null : name),
    });
    return { destroy: off };
  }
  const dropFolder = $derived(pinDrag ? (drag.zone?.el.dataset.folder ?? null) : null);
  // Near the list's top or bottom edge, a dragged host scrolls it.
  $effect(() => {
    if (!pinDrag) return;
    let frame = requestAnimationFrame(function step() {
      const r = scrollEl?.getBoundingClientRect();
      if (scrollEl && r && drag.x >= r.left && drag.x < r.right) {
        if (drag.y >= r.top && drag.y < r.top + 28) scrollEl.scrollTop -= 6;
        else if (drag.y < r.bottom && drag.y >= r.bottom - 28) scrollEl.scrollTop += 6;
      }
      frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  });
  const hostCount = $derived(hosts.list.hosts.length);
  const reviewCount = $derived(hosts.list.review?.length ?? 0);

  // The width (STYLE.md, Sidebar): 260 by default, 180-360 by the handle; remembered here, a
  // per-window convenience. Terminals measure once the drag ends (a layout move).
  const DEFAULT_WIDTH = 260;
  const WIDTH = 'skein.hostsWidth';
  const clampWidth = (w: number) => Math.min(360, Math.max(180, Math.round(w)));
  let width = $state(readWidth());
  let dragging = $state(false);
  function readWidth(): number {
    try {
      const w = Number(localStorage.getItem(WIDTH));
      return w ? clampWidth(w) : DEFAULT_WIDTH;
    } catch {
      return DEFAULT_WIDTH;
    }
  }
  function setWidth(w: number) {
    width = clampWidth(w);
    try {
      localStorage.setItem(WIDTH, String(width));
    } catch {
      /* not kept */
    }
  }
  function startResize(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const startW = width;
    dragging = true;
    layoutMotion.moving++;
    const move = (ev: PointerEvent) => setWidth(startW + ev.clientX - startX);
    const up = () => {
      dragging = false;
      layoutMotion.moving = Math.max(0, layoutMotion.moving - 1);
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  }

  // Collapsed groups, remembered across restarts (owner, 2026-11-20). Kept in the browser's
  // storage: a per-window convenience, not a setting.
  // The user's choice per group (true: collapsed); a group without one follows the config's
  // `#: group collapsed` (DESIGN §4a). The first format, a list of collapsed names, is still read.
  const COLLAPSED = 'skein.collapsedGroups';
  let choices = $state<Record<string, boolean>>(readCollapsed());
  function readCollapsed(): Record<string, boolean> {
    try {
      const v = JSON.parse(localStorage.getItem(COLLAPSED) ?? '{}');
      if (Array.isArray(v)) return Object.fromEntries(v.filter((x) => typeof x === 'string').map((x) => [x, true]));
      if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).filter(([, b]) => typeof b === 'boolean')) as Record<string, boolean>;
      return {};
    } catch {
      return {};
    }
  }
  const meta = (name: string) => hosts.list.groupMeta.find((g) => g.name === name);
  const isCollapsed = (name: string) => choices[name] ?? meta(name)?.collapsed ?? false;
  /** Folds (`shut`) or opens the groups `names`, remembered as a click on each would be. */
  function setShut(names: string[], shut: boolean) {
    choices = { ...choices, ...Object.fromEntries(names.map((n) => [n, shut])) };
    try {
      localStorage.setItem(COLLAPSED, JSON.stringify(choices));
    } catch {
      /* not kept */
    }
  }
  const toggle = (name: string) => setShut([name], !isCollapsed(name));
  /** A folder renamed: folded or open as it was. */
  export function folderRenamed(from: string, to: string) {
    if (choices[from] !== undefined) setShut([to], choices[from]);
  }

  // Folding from the menus (SKEIN-36, ./sidebarFold): the groups open and shut with Expand All
  // and Collapse All; Pinned opens with Expand All and stays as it is with Collapse All.
  onMount(() => {
    const offGroups = addFoldPart('groups', {
      canExpand: () => groups.some((g) => isCollapsed(g.name)),
      canCollapse: () => groups.some((g) => !isCollapsed(g.name)),
      expandAll: () => setShut(groups.map((g) => g.name), false),
      collapseAll: () => setShut(groups.map((g) => g.name), true),
    });
    const offPinned = addFoldPart('pinned', {
      canExpand: () => pinned.length > 0 && pinnedShut,
      canCollapse: () => false,
      expandAll: () => setPinnedShut(false),
      collapseAll: () => {},
    });
    return () => {
      offGroups();
      offPinned();
    };
  });

  /** A heading's menu (its own Expand and Collapse first), or the space under the list's. */
  function sideMenu(e: MouseEvent, own: MenuItem[]) {
    if (!onsidemenu) return;
    e.preventDefault();
    e.stopPropagation();
    onsidemenu(withAll(own), e.clientX, e.clientY);
  }

  function subtitle(h: Host): string {
    // A local shell profile or a command (SKEIN-46): what it runs.
    if (runsHere(h.kind)) return runsText(h.kind, h.params);
    const target = h.hostName ?? h.aliases[0] ?? '';
    // The route from ssh -G when known (patterns and Match count, nested jump hosts: SKEIN-26);
    // the host's own ProxyJump line until then.
    return [h.user ? `${h.user}@${target}` : target, viaText(hosts.routes[h.alias], h.proxyJump)].filter(Boolean).join(' · ');
  }
</script>

<nav
  class="hosts tk-sidebar tk-slide-x"
  class:tk-shut={!open}
  class:dragging
  inert={!open}
  aria-label="Hosts"
  style:width="{width}px"
  style:--hosts-width="{width}px"
>
  <!-- The sync's questions (SKEIN-40): a host gone from the config, a block edited outside
       Skein, a name taken. Nothing changes until the review sheet's choices. -->
  {#if reviewCount}
    <div class="tk-banner tk-warn review-banner" role="status">
      <LucideIcon name="triangle-alert" size={13} />
      <span class="tk-banner-text">~/.ssh/config changed: {reviewCount} to review</span>
      <button class="tk-btn" onclick={() => onreview?.()}>Review…</button>
    </div>
  {/if}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="scroll tk-scroll" bind:this={scrollEl} oncontextmenu={(e) => !e.defaultPrevented && sideMenu(e, foldermenu?.(null) ?? [])}>
    {#if hosts.loaded && hosts.list.hosts.length === 0}
      <p class="empty">No hosts yet. Add one with + below, or connect with {mod}K: an alias or user@host:port.</p>
    {/if}
    {#if hosts.list.storeError}
      <p class="warning">The connection store could not be opened ({hosts.list.storeError}): the list is ~/.ssh/config's alone.</p>
    {/if}
    {#if pinned.length || pinDrag}
      <section class="tk-side-pinned" class:tk-drop-here={pinOver && (!pinned.length || pinnedShut)} bind:this={pinnedEl} aria-label="Pinned hosts">
        <button
          class="tk-side-heading"
          onclick={togglePinned}
          oncontextmenu={(e) =>
            sideMenu(e, foldEntries({ expand: pinnedShut && pinned.length > 0, collapse: !pinnedShut }, () => setPinnedShut(false), () => setPinnedShut(true)))}
          aria-expanded={!pinnedShut}
        >
          <span class="tk-chev" class:tk-open={!pinnedShut}>›</span>
          <span class="gname">Pinned</span>
          {#if pinnedShut && pinned.length}<span class="tk-badge" transition:fadeMotion>{pinned.length}</span>{/if}
        </button>
        {#if !pinned.length}<p class="tk-side-pinned-hint">Drop a host here to pin it</p>{/if}
        {#if !pinnedShut && pinned.length}
        <div class="group-hosts" transition:heightMotion>
        {#each pinned as alias, i (alias)}
          {@const h = hosts.find(alias)}
          {#if dropAt === i}<div class="tk-side-dropline"></div>{/if}
          {#if h}
            <div class="tk-side-row host" class:tk-missing={isMissing(h)} data-pinned title={[subtitle(h), stateText(h)].filter(Boolean).join('\n')} oncontextmenu={(e) => menu(e, h)} onmousedown={noWordSelect} role="listitem">
              <button class="host-main" onpointerdown={(e) => ondrag(e, h)} onclick={() => onconnect(h)} aria-label="Connect to {h.alias}">
                {#if h.icon || kindIcon(h.kind)}
                  <span class="icon"><LucideIcon name={h.icon ?? kindIcon(h.kind)} size={13} color={h.iconColor ?? h.tabColor ?? 'currentColor'} /></span>
                {:else}
                  <span class="dot" style:background={h.tabColor ?? 'var(--text-tertiary)'}></span>
                {/if}
                <span class="name" style:color={h.textColor || null}>{h.title ?? h.alias}</span>
                {#if needsReview(h)}<span class="review-mark" aria-label={stateText(h)}><LucideIcon name="triangle-alert" size={11} /></span>{/if}
                {#if tunnels.runningHosts.has(h.alias)}<span class="tunnel-mark" title="Tunnels running"><Icon name="tunnel" size={11} /></span>{/if}
                {#if openCounts[h.alias]}<span class="tk-badge">{openCounts[h.alias]}</span>{/if}
              </button>
              <button class="info" onclick={() => hosts.unpin(alias)} aria-label="Unpin {alias}" title="Unpin"><Icon name="close" size={12} /></button>
            </div>
          {:else}
            <!-- Not a host any more (removed from Skein too): shown dimmed, never dropped silently. -->
            <div class="tk-side-row host tk-missing" data-pinned title="{alias} is no longer a host" role="listitem">
              <span class="dot"></span>
              <span class="name">{alias}</span>
              <button class="info" onclick={() => hosts.unpin(alias)} aria-label="Unpin {alias}" title="Unpin"><Icon name="close" size={12} /></button>
            </div>
          {/if}
        {/each}
        {#if dropAt === pinned.length}<div class="tk-side-dropline"></div>{/if}
        </div>
        {/if}
      </section>
    {/if}
    <TunnelList onmenu={ontunnelmenu} onadd={onaddtunnel} onheadingmenu={sideMenu} />
    {#each groups as g (g.name)}
      {@const shut = isCollapsed(g.name)}
      {@const gm = meta(g.name)}
      <section class="tk-side-group" class:tk-drop-here={dropFolder === g.name} data-folder={g.name} use:folderZone={g.name}>
        <button
          class="tk-side-heading"
          onclick={() => toggle(g.name)}
          oncontextmenu={(e) =>
            sideMenu(e, [...foldEntries({ expand: shut, collapse: !shut }, () => setShut([g.name], false), () => setShut([g.name], true)), ...(foldermenu?.(g.name) ?? [])])}
          aria-expanded={!shut}
          title={g.name}
        >
          <span class="tk-chev" class:tk-open={!shut}>›</span>
          {#if gm?.icon}<span class="gicon"><LucideIcon name={gm.icon} size={12} color={gm.color ?? 'currentColor'} /></span>{/if}
          <span class="gname">{g.name}</span>
          {#if shut}<span class="tk-badge" transition:fadeMotion>{g.hosts.length}</span>{/if}
        </button>
        {#if !shut}
        <div class="group-hosts" transition:heightMotion>
        {#each g.hosts as h (h.alias)}
          <div class="tk-side-row host" class:tk-missing={isMissing(h)} title={[h.title ? `${h.alias} · ${subtitle(h)}` : subtitle(h), stateText(h), ...h.notes].filter(Boolean).join('\n')} oncontextmenu={(e) => menu(e, h)} onmousedown={noWordSelect} role="listitem">
            <button class="host-main" onpointerdown={(e) => ondrag(e, h)} onclick={() => onconnect(h)} aria-label="Connect to {h.alias}">
              {#if h.icon || kindIcon(h.kind)}
                <span class="icon"><LucideIcon name={h.icon ?? kindIcon(h.kind)} size={13} color={h.iconColor ?? h.tabColor ?? 'currentColor'} /></span>
              {:else}
                <span class="dot" style:background={h.tabColor ?? 'var(--text-tertiary)'}></span>
              {/if}
              <span class="name" style:color={h.textColor || null}>{h.title ?? h.alias}</span>
              {#if needsReview(h)}<span class="review-mark" aria-label={stateText(h)}><LucideIcon name="triangle-alert" size={11} /></span>{/if}
              {#if kindTag(h.kind, h.params)}<span class="kind-tag" class:plain={kindTag(h.kind, h.params) === 'FTP'} title={kindTag(h.kind, h.params) === 'FTP' ? 'FTP: unencrypted, kept in Skein' : `${kindTag(h.kind, h.params)}: kept in Skein`}>{kindTag(h.kind, h.params)}</span>
              {/if}
              {#if tunnels.runningHosts.has(h.alias)}<span class="tunnel-mark" title="Tunnels running"><Icon name="tunnel" size={11} /></span>{/if}
              {#if openCounts[h.alias]}
                <span class="tk-badge" title="{openCounts[h.alias]} open {openCounts[h.alias] === 1 ? 'tab' : 'tabs'}">{openCounts[h.alias]}</span>
              {/if}
            </button>
            <button class="info" onclick={() => oninfo(h)} aria-label="Settings and details for {h.alias}" title="Details and settings"
              ><Icon name="info" size={13} /></button
            >
          </div>
        {:else}
          <p class="no-hosts">No hosts: drag one here</p>
        {/each}
        </div>
        {/if}
      </section>
    {/each}

    {#if hosts.list.patterns.length > 0}
      <section>
        <h3 class="tk-side-heading">Patterns (apply via ssh -G)</h3>
        {#each hosts.list.patterns as p (p.file + p.line)}
          <div class="tk-side-row pattern" title="{p.file}:{p.line}">Host {p.patterns.join(' ')}</div>
        {/each}
      </section>
    {/if}
    {#if hosts.list.matches.length > 0}
      <section>
        <h3 class="tk-side-heading">Match blocks (not read by Skein)</h3>
        {#each hosts.list.matches as m (m.file + m.line)}
          <div class="tk-side-row pattern" title="{m.file}:{m.line}">Match {m.criteria}</div>
        {/each}
      </section>
    {/if}
    {#each hosts.list.warnings as w (w)}
      <p class="warning">{w}</p>
    {/each}
  </div>
  <!-- One status line (STYLE.md, Sidebar): the hosts and the sessions, then two small actions. -->
  <div class="tk-side-footer footer" title="Skein{version ? ` ${version}` : ''}">
    <span class="tk-status-dot" class:warn={hosts.list.warnings.length > 0}></span>
    <span class="status">{hostCount} {hostCount === 1 ? 'host' : 'hosts'} · {sessions} {sessions === 1 ? 'session' : 'sessions'}</span>
    <button
      class="tk-icon-btn tk-small"
      onpointerdown={(e) => ondrag(e, null)}
      onclick={onlocal}
      aria-label="Local shell"
      title="Local shell ({mod}T)"><Icon name="terminal" size={13} /></button
    >
    <button
      class="tk-icon-btn tk-small"
      onclick={(e) => {
        const r = e.currentTarget.getBoundingClientRect();
        onadd(r.left, r.bottom);
      }}
      aria-label="New host, Quick connect, Sync"
      title="New SSH Host…, Quick Connect…, Sync"><Icon name="plus" size={13} /></button
    >
  </div>
  <!-- Wider or narrower, 180-360 px; a double-click puts 260 back (STYLE.md, Sidebar). -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="tk-sidebar-handle" class:tk-dragging={dragging} onpointerdown={startResize} ondblclick={() => setWidth(DEFAULT_WIDTH)}></div>
</nav>

<style>
  /* theme-kit draws the sidebar, its headings, rows, counts and footer (.tk-sidebar,
     .tk-side-heading, .tk-side-row, .tk-badge, .tk-side-footer; STYLE.md, Sidebar). */
  .hosts {
    flex-shrink: 0;
  }
  /* Dragging the handle: the width follows the pointer, not the slide's transition. */
  .hosts.dragging {
    transition: none;
  }
  /* The content keeps its width while the list slides shut, so it slides out, not squeezed. */
  .scroll,
  .footer {
    min-width: var(--hosts-width);
    box-sizing: border-box;
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    padding: 6px 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  section {
    display: flex;
    flex-direction: column;
  }
  h3.tk-side-heading {
    margin: 0;
  }
  /* A heading that folds (a group, Pinned) is theme-kit's button.tk-side-heading (rc.6): its
     reset, its hover and its folded count. */
  .gicon {
    display: inline-flex;
  }
  .gname {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .host-main {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0 0 0 8px;
    background: transparent;
    border: none;
    color: inherit;
    font: inherit;
    text-align: left;
  }
  .icon {
    display: inline-flex;
    flex: none;
    width: 13px;
    color: var(--text-tertiary);
  }
  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    margin: 0 3px;
    border-radius: 50%;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* A host waiting in the review sheet (SKEIN-40): amber, as the banner's icon. */
  .review-mark {
    flex: none;
    display: grid;
    place-items: center;
    color: #ff9500;
  }
  /* A kind that is not ssh (SKEIN-46, PLAN.md: SHELL, CMD, MOSH): a small tag after the name. */
  /* Plain FTP sends the password and files unencrypted (SKEIN-41): its tag says so in colour. */
  .kind-tag.plain {
    border-color: color-mix(in srgb, var(--danger) 55%, transparent);
    color: var(--danger);
  }
  .kind-tag {
    flex: none;
    padding: 0 4px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm, 4px);
    color: var(--text-tertiary);
    font-size: 9px;
    line-height: 13px;
    letter-spacing: 0.04em;
  }
  /* Dimmed as Pinned's missing rows (theme-kit .tk-side-pinned .tk-missing), in the groups too. */
  .tk-side-row.tk-missing {
    opacity: 0.5;
  }
  .review-banner {
    min-width: var(--hosts-width);
  }
  /* A host with a tunnel running (SKEIN-23): a small ⇄ after its name, the accent's colour. */
  .tunnel-mark {
    flex: none;
    display: grid;
    place-items: center;
    color: var(--accent-line);
  }
  /* The details button: Lucide's info at 13 px, shown while the row is hovered. */
  .info {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 18px;
    height: 18px;
    padding: 0;
    border: none;
    border-radius: var(--radius-sm, 4px);
    background: transparent;
    color: var(--text-tertiary);
    visibility: hidden;
  }
  .host:hover .info,
  .info:focus-visible {
    visibility: visible;
  }
  .info:hover {
    background: var(--bg-item-hover);
    color: var(--text-primary);
  }
  .tk-side-row.host {
    padding: 0 2px 0 0;
  }
  .pattern {
    color: var(--text-tertiary);
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .no-hosts {
    margin: 0 4px;
    padding: 3px 8px 3px 27px; /* under the hosts' names */
    color: var(--text-tertiary);
    font-size: 11px;
  }
  .empty,
  .warning {
    margin: 0;
    padding: 2px 12px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .warning {
    color: var(--group-staging);
    overflow-wrap: anywhere;
  }
  .status {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  /* The dot: green when the ssh config read cleanly, amber with warnings (as Kairo's). */
  .tk-status-dot {
    color: #34c759;
  }
  .tk-status-dot.warn {
    color: #ff9500;
  }
</style>
