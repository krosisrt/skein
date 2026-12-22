<script lang="ts">
  /**
   * The Files panel (SKEIN-24, docs/sftp/PLAN.md; owner 2026-12-13: a panel beside the terminal,
   * following the shell's directory): the focused tab's host, over the system ssh's sftp
   * subsystem (src-tauri files.rs). Drop files on it to upload; Download goes to the download folder (Settings › General, SKEIN-43; Downloads unless chosen).
   */
  import { onMount, untrack } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { heightMotion } from '@krosis/theme-kit/svelte';
  import Icon from './Icon.svelte';
  import PaneMenu from './PaneMenu.svelte';
  import { askText, confirmAction } from './dialog';
  import { conflicts, crumbs, expandHome, humanSize, join, nextSelection, parent, shortDate, visible, type Entry, type Transfer } from './files';

  let {
    host,
    cwd,
    mod,
    onclose,
    oncd,
    copy,
    inTab = false,
    showing = true,
  }: {
    /** The focused tab's host (an ssh tab), or null. */
    host: string | null;
    /** The focused tab's shell directory (OSC 7), when it reports one. */
    cwd: string | null;
    mod: string;
    onclose: () => void;
    /** Types `cd '<path>'` into the focused terminal. */
    oncd: (path: string) => void;
    copy: (text: string) => void;
    /** In a pane tab of its own (SKEIN-41: a Files tab): no terminal beside it, so no Follow,
     *  no cd Here, no shell setup; the tab's own × closes it. */
    inTab?: boolean;
    /** Shown now: a Files tab hidden under another tab of its pane keeps its place, so a drop
     *  there must not reach it. */
    showing?: boolean;
  } = $props();

  const FOLLOW = 'skein.filesFollow';
  const HIDDEN = 'skein.filesHidden';
  const stored = (k: string, d: boolean) => {
    try {
      const v = localStorage.getItem(k);
      return v === null ? d : v === '1';
    } catch {
      return d;
    }
  };
  const store = (k: string, v: boolean) => {
    try {
      localStorage.setItem(k, v ? '1' : '0');
    } catch {
      /* not kept */
    }
  };
  let follow = $state(stored(FOLLOW, true));
  let hidden = $state(stored(HIDDEN, false));

  // A shell that reports no folder (no OSC 7, no title stock bash sets: SKEIN-37): after a few
  // seconds of Follow with nothing, a note offers to set it up (asked first); it can be put away
  // for a host, remembered on this machine.
  const OSC7_SHUT = 'skein.osc7Dismissed';
  const readShut = (): string[] => {
    try {
      const v = JSON.parse(localStorage.getItem(OSC7_SHUT) ?? '[]');
      return Array.isArray(v) ? v.filter((x) => typeof x === 'string') : [];
    } catch {
      return [];
    }
  };
  let osc7Shut = $state<string[]>(readShut());
  let silent = $state(false);
  /** The shown host's `folder_setup` (off unless its settings, group or defaults say so: owner,
   *  2026-12-15): without it the note never shows. */
  let offerSetup = $state(false);
  async function readOffer(h: string) {
    try {
      const r = await invoke<{ key: string; value: unknown }[]>('host_settings', { alias: h });
      if (shown === h) offerSetup = r.find((x) => x.key === 'folder_setup')?.value === true;
    } catch {
      offerSetup = false;
    }
  }
  let osc7Note = $state('');
  $effect(() => {
    const c = cwd;
    const h = host;
    silent = false;
    if (!follow || !h || c) return;
    const t = setTimeout(() => (silent = true), 4000);
    return () => clearTimeout(t);
  });
  function shutOsc7(h: string) {
    osc7Shut = [...new Set([...osc7Shut, h])];
    try {
      localStorage.setItem(OSC7_SHUT, JSON.stringify(osc7Shut));
    } catch {
      /* not kept */
    }
  }
  async function setUpOsc7() {
    const h = shown;
    if (!h) return;
    const yes = await confirmAction(
      `Let the shell on ${h} report its folder?`,
      `Skein adds a few lines at the end of ~/.bashrc (bash) or ~/.zshrc (zsh) on ${h}: at each prompt the shell then tells Skein which folder it is in, and the Files panel follows it. Sessions started after it only. Nothing else is changed.`,
      'Add the Lines',
    );
    if (!yes) return;
    try {
      const r = await invoke<{ done: 'added' | 'there'; file: string }>('files_osc7_setup', { host: h });
      osc7Note = r.done === 'added' ? `Added to ${r.file} on ${h}. Open a new tab to ${h} for the panel to follow it.` : `${r.file} on ${h} has the lines already: open a new tab to ${h}.`;
      shutOsc7(h);
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  /** The host shown, the folder shown in it, and where each host was left. */
  let shown = $state<string | null>(null);
  let path = $state('');
  const lastPath = new Map<string, string>();
  /** Each host's home, where the panel opened: a `~` from the title goes under it (SKEIN-37). */
  const homes = new Map<string, string>();
  let entries = $state<Entry[]>([]);
  let loading = $state(false);
  let error = $state('');
  /** The selected names (click one; Shift-click a run from the anchor; ⌘-click, Ctrl-click on
   *  Linux, adds or removes one: the owner, 2026-12-13). */
  let picked = $state<string[]>([]);
  let anchor: string | null = null;
  let transfers = $state<Transfer[]>([]);
  // A finished transfer folds away 10 s after it ends (owner, 2026-12-15: "do they disappear?");
  // a failed or stopped one stays until it is cleared; one under the pointer waits until it is
  // left (Reveal stays in reach).
  const KEEP_MS = 10_000;
  const fadeTimers = new Map<number, ReturnType<typeof setTimeout>>();
  let overTransfer: number | null = null;
  function fadeLater(id: number) {
    clearTimeout(fadeTimers.get(id));
    fadeTimers.set(
      id,
      setTimeout(() => {
        fadeTimers.delete(id);
        if (overTransfer !== id) transfers = transfers.filter((x) => x.id !== id);
      }, KEEP_MS),
    );
  }
  function leaveTransfer(t: Transfer) {
    overTransfer = null;
    if (t.state === 'done' && !fadeTimers.has(t.id)) fadeLater(t.id);
  }
  let menu = $state<{ e: Entry | null; x: number; y: number } | null>(null);
  /** A drop or Upload… whose names exist already: what to do with them. */
  let pendingUpload = $state<{ paths: string[]; names: string[] } | null>(null);
  let dropOver = $state(false);
  let panel: HTMLElement | undefined = $state();
  let editing = $state(false);
  let typed = $state('');

  const rows = $derived(visible(entries, hidden));

  async function go(to: string) {
    const h = shown;
    if (!h) return;
    loading = true;
    error = '';
    try {
      const list = await invoke<Entry[]>('files_list', { host: h, path: to });
      if (shown !== h) return;
      entries = list;
      path = to;
      lastPath.set(h, to);
      picked = [];
      anchor = null;
    } catch (e) {
      if (shown === h) error = String(e);
    } finally {
      loading = false;
    }
  }

  async function openHost(h: string) {
    shown = h;
    entries = [];
    path = '';
    error = '';
    loading = true;
    try {
      const home = await invoke<string>('files_open', { host: h });
      if (shown !== h) return;
      homes.set(h, home);
      void readOffer(h);
      const start = (follow && expandHome(untrack(() => cwd), home)) || lastPath.get(h) || home;
      await go(start);
      if (!path) await go(home);
    } catch (e) {
      if (shown === h) {
        error = String(e);
        loading = false;
      }
    }
  }

  // The focused tab's host: its files (where it was left, or where its shell is). A Files tab
  // opens its host when first shown, as a restored terminal connects (SKEIN-41: hidden ones
  // restored at start all asked for their logins at once).
  $effect(() => {
    const h = host;
    if (h && h !== untrack(() => shown) && (!inTab || showing)) void openHost(h);
    if (!h) shown = null;
  });

  // Following the shell: a new directory reported by the focused tab's shell (OSC 7, or the
  // title's `~/…` put under the host's home: SKEIN-37).
  $effect(() => {
    const h = untrack(() => shown);
    const c = expandHome(cwd, h ? homes.get(h) : null);
    if (follow && c && h === host && c !== untrack(() => path)) void go(c);
  });

  onMount(() => {
    const un = listen<Transfer>('files-transfer', (ev) => {
      const t = ev.payload;
      // A Files tab shows its own host's transfers; the panel beside the terminals shows all.
      if (inTab && t.host !== host) return;
      const i = transfers.findIndex((x) => x.id === t.id);
      if (i >= 0) transfers[i] = t;
      else transfers = [t, ...transfers].slice(0, 30);
      if (t.state === 'done') fadeLater(t.id);
      // An upload into the folder shown: the listing follows.
      if (t.up && t.state === 'done' && t.host === shown && t.path === path) void go(path);
    });
    // A host's settings changed (folder_setup, in Settings or Host settings): read it again.
    const unSettings = listen('hosts-changed', () => shown && void readOffer(shown));
    // Files dropped from Finder or the desktop, over the panel: uploaded to the folder shown.
    let unDrop: (() => void) | undefined;
    void import('@tauri-apps/api/webview').then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent((ev) => {
          const p = ev.payload;
          if (p.type === 'leave') {
            dropOver = false;
            return;
          }
          const inside = (pos: { x: number; y: number }) => {
            const r = panel?.getBoundingClientRect();
            const x = pos.x / devicePixelRatio;
            const y = pos.y / devicePixelRatio;
            return !!r && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
          };
          if (p.type === 'over' || p.type === 'enter') dropOver = showing && inside(p.position);
          else if (p.type === 'drop') {
            const ok = showing && inside(p.position);
            dropOver = false;
            if (ok && p.paths.length) upload(p.paths);
          }
        })
        .then((f) => (unDrop = f)),
    );
    return () => {
      void un.then((f) => f());
      void unSettings.then((f) => f());
      unDrop?.();
      fadeTimers.forEach((t) => clearTimeout(t));
      // The panel closed: the host's connection with it (a transfer under way keeps its own).
      const h = untrack(() => shown);
      if (h && !untrack(() => transfers).some((t) => t.state === 'running')) void invoke('files_close', { host: h });
    };
  });

  function upload(paths: string[]) {
    if (!shown || !path) return;
    const names = conflicts(paths, entries);
    if (names.length) pendingUpload = { paths, names };
    else void send(paths, 'keep');
  }

  async function send(paths: string[], exists: 'replace' | 'keep' | 'skip') {
    pendingUpload = null;
    try {
      await invoke('files_upload', { host: shown, dir: path, paths, exists });
    } catch (e) {
      error = String(e);
    }
  }

  async function uploadPick() {
    try {
      await invoke('files_upload_pick', { host: shown, dir: path });
    } catch (e) {
      error = String(e);
    }
  }

  const multiKey = (ev: MouseEvent | KeyboardEvent) => (mod === '⌘' ? ev.metaKey : ev.ctrlKey);

  /** A click on a row: one, a run (Shift), or one more or less (⌘, Ctrl on Linux). */
  function pick(e: Entry, ev: MouseEvent) {
    const next = nextSelection(
      rows.map((r) => r.name),
      picked,
      anchor,
      e.name,
      ev.shiftKey,
      multiKey(ev),
    );
    picked = next.picked;
    anchor = next.anchor;
  }

  function onListKey(ev: KeyboardEvent) {
    if (multiKey(ev) && !ev.shiftKey && !ev.altKey && ev.code === 'KeyA') {
      ev.preventDefault();
      picked = rows.map((r) => r.name);
    } else if (ev.key === 'Escape' && picked.length) {
      ev.preventDefault();
      picked = [];
    }
  }

  /** The selected entries, in the list's order. */
  function chosen(): Entry[] {
    return rows.filter((r) => picked.includes(r.name));
  }

  // Drag out to Finder or the desktop (SKEIN-42, macOS): a press on a row and a move of a few
  // pixels, the button still down, starts AppKit's own drag of the selection (the row alone if it
  // is not in it); each file is downloaded where it is dropped (src-tauri dragout.rs).
  const dragOut = mod === '⌘';
  let press: { x: number; y: number; e: Entry } | null = null;
  /** A drag out just started: the release Skein gives WebKit afterwards (dragout.rs) ends in a
   *  click on the row, which must not change the selection. */
  let dragged = false;
  function rowDown(ev: PointerEvent, e: Entry) {
    press = dragOut && ev.button === 0 && !ev.shiftKey && !multiKey(ev) ? { x: ev.clientX, y: ev.clientY, e } : null;
  }
  // Not `ev.buttons`: after AppKit's drag, WebKit never saw that button come up and may report
  // the next press without it (the Mac look: a second drag did not start). A release or a cancel
  // ends the press instead.
  function rowMove(ev: PointerEvent) {
    if (!press) return;
    if (Math.hypot(ev.clientX - press.x, ev.clientY - press.y) < 5) return;
    const e = press.e;
    press = null;
    if (!picked.includes(e.name)) {
      picked = [e.name];
      anchor = e.name;
    }
    const list = chosen();
    dragged = true;
    void invoke('files_drag_out', { host: shown, items: list.map((x) => ({ path: join(path, x.name), dir: x.dir })) }).catch((err) => (error = String(err)));
  }

  async function download(list: Entry[], ask = false) {
    if (!list.length) return;
    try {
      await invoke('files_download', { host: shown, paths: list.map((e) => join(path, e.name)), ask });
    } catch (err) {
      error = String(err);
    }
  }

  async function newFolder() {
    const name = await askText('New folder', `In ${path}`, '', 'Create');
    if (!name?.trim()) return;
    try {
      await invoke('files_mkdir', { host: shown, path: join(path, name.trim()) });
      await go(path);
      picked = [name.trim()];
    } catch (e) {
      error = String(e);
    }
  }

  async function rename(e: Entry) {
    const name = await askText(`Rename “${e.name}”`, `In ${path}`, e.name, 'Rename');
    if (!name?.trim() || name.trim() === e.name) return;
    try {
      await invoke('files_rename', { host: shown, from: join(path, e.name), to: join(path, name.trim()) });
      await go(path);
      picked = [name.trim()];
    } catch (err) {
      error = String(err);
    }
  }

  async function remove(list: Entry[]) {
    const one = list.length === 1 ? list[0] : undefined;
    if (!list.length) return;
    const what = one
      ? one.dir
        ? `the folder “${one.name}” and everything in it`
        : `“${one.name}”`
      : `${list.length} items${list.some((e) => e.dir) ? ' (folders with everything in them)' : ''}`;
    if (!(await confirmAction(`Delete ${what}?`, `On ${shown}, in ${path}. This cannot be undone.`, 'Delete'))) return;
    try {
      for (const e of list) await invoke('files_remove', { host: shown, path: join(path, e.name) });
    } catch (err) {
      error = String(err);
    }
    await go(path);
  }

  async function typedPath() {
    editing = false;
    const t = typed.trim();
    if (!t || !shown) return;
    try {
      await go(await invoke<string>('files_canonical', { host: shown, path: t.startsWith('/') ? t : join(path, t) }));
    } catch (e) {
      error = String(e);
    }
  }

  function menuItems(e: Entry | null) {
    if (!e) {
      return [
        { label: 'Upload…', run: () => void uploadPick() },
        { label: 'New Folder…', run: () => void newFolder() },
        { label: 'Copy Path', rule: true, run: () => copy(path) },
        ...(inTab ? [] : [{ label: 'cd Here', run: () => oncd(path) }]),
      ];
    }
    const list = chosen();
    if (list.length > 1) {
      return [
        { label: `Download ${list.length} Items`, run: () => void download(list) },
        { label: 'Download To…', run: () => void download(list, true) },
        { label: `Delete ${list.length} Items…`, rule: true, run: () => void remove(list) },
        { label: 'Copy Paths', rule: true, run: () => copy(list.map((x) => join(path, x.name)).join('\n')) },
      ];
    }
    const full = join(path, e.name);
    return [
      ...(e.dir ? [{ label: 'Open', run: () => void go(full) }] : []),
      { label: 'Download', run: () => void download([e]) },
      { label: 'Download To…', run: () => void download([e], true) },
      { label: 'Rename…', rule: true, run: () => void rename(e) },
      { label: 'Delete…', run: () => void remove([e]) },
      { label: 'Copy Path', rule: true, run: () => copy(full) },
      ...(e.dir && !inTab ? [{ label: 'cd Here', run: () => oncd(full) }] : []),
    ];
  }

  function percent(t: Transfer): number {
    return t.total > 0 ? Math.min(100, Math.round((t.done / t.total) * 100)) : t.state === 'done' ? 100 : 0;
  }
</script>

<!-- A release anywhere ends a press on a row (the drag out, SKEIN-42). -->
<svelte:window onpointerup={() => (press = null)} />

<aside class="files" class:in-tab={inTab} class:drop={dropOver} bind:this={panel} aria-label="Files">
  <header>
    <Icon name="files" size={13} />
    {#if !inTab}<span class="title">Files</span>{/if}
    <span class="host" title={shown ?? ''}>{shown ?? ''}</span>
    <span class="grow"></span>
    {#if !inTab}
      <button class="tk-icon-btn tk-small" onclick={onclose} aria-label="Close the Files panel" title="Close ({mod === '⌘' ? '⌘⇧F' : 'Ctrl+Shift+Alt+F'})"><Icon name="close" size={12} /></button>
    {/if}
  </header>

  {#if !host}
    <p class="empty">Files are shown for an ssh tab. This one is a local shell, or there is no tab.</p>
  {:else}
    <div class="bar">
      <button class="tk-icon-btn tk-small" onclick={() => void go(parent(path))} disabled={!path || path === '/'} aria-label="Up" title="Up"><Icon name="moveUp" size={13} /></button>
      {#if editing}
        <!-- svelte-ignore a11y_autofocus -->
        <input
          class="path-field"
          bind:value={typed}
          autofocus
          spellcheck="false"
          aria-label="Go to a path"
          onkeydown={(e) => {
            if (e.key === 'Enter') void typedPath();
            else if (e.key === 'Escape') editing = false;
          }}
          onblur={() => (editing = false)}
        />
      {:else}
        <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
        <div class="crumbs" ondblclick={() => ((typed = path), (editing = true))} title="Double-click to type a path">
          {#each crumbs(path) as c (c.path)}
            <button class="crumb" onclick={() => void go(c.path)}>{c.name}</button>
          {/each}
        </div>
      {/if}
      <button class="tk-icon-btn tk-small" onclick={() => void go(path)} aria-label="Refresh" title="Refresh"><Icon name="refresh" size={12} /></button>
      <button class="tk-icon-btn tk-small" onclick={(e) => (menu = { e: null, x: e.clientX, y: e.clientY })} aria-label="More" title="Upload, new folder, copy path, cd here"><Icon name="more" size={13} /></button>
    </div>
    <div class="switches">
      {#if !inTab}<label><input type="checkbox" bind:checked={follow} onchange={() => store(FOLLOW, follow)} /> Follow the terminal</label>{/if}
      <label><input type="checkbox" bind:checked={hidden} onchange={() => store(HIDDEN, hidden)} /> Hidden files</label>
    </div>

    {#if pendingUpload}
      <div class="tk-banner tk-warn conflict" role="alert">
        <span class="tk-banner-text">{pendingUpload.names.length === 1 ? `“${pendingUpload.names[0]}” is` : `${pendingUpload.names.length} names are`} here already.</span>
        <button class="tk-btn" onclick={() => pendingUpload && void send(pendingUpload.paths, 'replace')}>Replace</button>
        <button class="tk-btn" onclick={() => pendingUpload && void send(pendingUpload.paths, 'keep')}>Keep Both</button>
        <button class="tk-btn" onclick={() => pendingUpload && void send(pendingUpload.paths, 'skip')}>Skip</button>
        <button class="tk-icon-btn tk-small" onclick={() => (pendingUpload = null)} aria-label="Cancel the upload"><Icon name="close" size={12} /></button>
      </div>
    {/if}
    {#if !inTab && offerSetup && follow && silent && shown && shown === host && !osc7Shut.includes(shown)}
      <div class="tk-banner tk-warn" role="status">
        <span class="tk-banner-text">This shell does not say which folder it is in, so the panel cannot follow it.</span>
        <button class="tk-btn" onclick={() => void setUpOsc7()}>Set It Up…</button>
        <button class="tk-icon-btn tk-small" onclick={() => shown && shutOsc7(shown)} aria-label="Not for this host" title="Not for this host"><Icon name="close" size={12} /></button>
      </div>
    {/if}
    {#if osc7Note}
      <div class="tk-banner" role="status">
        <span class="tk-banner-text">{osc7Note}</span>
        <button class="tk-icon-btn tk-small" onclick={() => (osc7Note = '')} aria-label="Dismiss"><Icon name="close" size={12} /></button>
      </div>
    {/if}
    {#if error}
      <div class="tk-banner tk-error" role="alert">
        <span class="tk-banner-text">{error}</span>
        <button class="tk-btn" onclick={() => (path ? void go(path) : shown && void openHost(shown))}>Try Again</button>
      </div>
    {/if}

    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="list"
      role="listbox"
      tabindex="-1"
      aria-label="Files of {shown}"
      aria-multiselectable="true"
      onkeydown={onListKey}
      oncontextmenu={(ev) => {
        ev.preventDefault();
        menu = { e: null, x: ev.clientX, y: ev.clientY };
      }}
    >
      {#if loading && !entries.length}
        <p class="empty">Opening {shown}… (a login may be asked)</p>
      {:else if !rows.length && !error}
        <p class="empty">Empty{entries.length ? ' (hidden files only)' : ''}. Drop files here to upload them.</p>
      {/if}
      {#each rows as e (e.name)}
        <button
          class="row"
          class:sel={picked.includes(e.name)}
          role="option"
          aria-selected={picked.includes(e.name)}
          title={e.name}
          onclick={(ev) => (dragged ? (dragged = false) : pick(e, ev))}
          onpointerdown={(ev) => rowDown(ev, e)}
          onpointermove={rowMove}
          onpointerup={() => (press = null)}
          onpointercancel={() => (press = null)}
          ondblclick={() => (e.dir ? void go(join(path, e.name)) : void download([e]))}
          oncontextmenu={(ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            // A right click on a row outside the selection selects it alone; inside, the menu is
            // for the whole selection.
            if (!picked.includes(e.name)) {
              picked = [e.name];
              anchor = e.name;
            }
            menu = { e, x: ev.clientX, y: ev.clientY };
          }}
        >
          <span class="kind" class:dir={e.dir}>{e.dir ? '▸' : ''}</span>
          <span class="name">{e.name}{e.link ? ' ↗' : ''}</span>
          <span class="size">{e.dir ? '' : humanSize(e.size)}</span>
          <span class="date">{shortDate(e.modified)}</span>
        </button>
      {/each}
    </div>
    {#if dropOver}<div class="drop-hint">Drop to upload into {path}</div>{/if}
  {/if}

  {#if transfers.length}
    <footer>
      {#each transfers as t (t.id)}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="transfer {t.state}" out:heightMotion onmouseenter={() => (overTransfer = t.id)} onmouseleave={() => leaveTransfer(t)}>
          <span class="dir">{t.up ? '↑' : '↓'}</span>
          <span class="tname" title={t.error ?? t.path ?? t.name}>{t.name}</span>
          {#if t.state === 'running'}
            <span class="tk-progress transfer-bar" class:tk-waiting={percent(t) === 0}><span class="tk-progress-fill" style:width="{percent(t)}%"></span></span>
            <span class="pct">{percent(t)}%</span>
            <button class="tk-icon-btn tk-small" onclick={() => void invoke('files_stop', { id: t.id })} aria-label="Stop" title="Stop"><Icon name="close" size={11} /></button>
          {:else}
            <span class="what">{t.state === 'done' ? humanSize(t.done) : t.state === 'stopped' ? 'stopped' : (t.error ?? 'failed')}</span>
            {#if t.state === 'done' && !t.up && t.path}
              <button class="link" onclick={() => t.path && void invoke('files_reveal', { path: t.path })}>Reveal</button>
            {/if}
            <button class="tk-icon-btn tk-small" onclick={() => (transfers = transfers.filter((x) => x.id !== t.id))} aria-label="Clear" title="Clear"><Icon name="close" size={11} /></button>
          {/if}
        </div>
      {/each}
    </footer>
  {/if}

  {#if menu}
    {#key menu}
      <PaneMenu x={menu.x} y={menu.y} items={menuItems(menu.e)} onclose={() => (menu = null)} />
    {/key}
  {/if}
</aside>

<style>
  /* The sidebar's surface (theme-kit §4b), on the right; a divider on its left. */
  /* A Files tab (SKEIN-41) fills its pane. */
  .files.in-tab {
    flex: 1;
    width: auto;
    height: 100%;
    border-left: none;
  }
  .files {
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
  .files.drop {
    outline: 2px solid var(--accent-line);
    outline-offset: -2px;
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
  .host {
    color: var(--text-tertiary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .grow {
    flex: 1;
  }
  .bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 6px 2px;
  }
  .crumbs {
    flex: 1;
    min-width: 0;
    display: flex;
    overflow-x: auto;
    white-space: nowrap;
    scrollbar-width: none;
  }
  .crumb {
    padding: 2px 4px;
    border: none;
    border-radius: 4px;
    background: none;
    color: var(--text-secondary);
    font: inherit;
    font-family: var(--font-mono);
    font-size: 11.5px;
  }
  .crumb:not(:first-child)::before {
    content: '/';
    margin-right: 4px;
    color: var(--text-tertiary);
  }
  .crumb:first-child {
    font-weight: 600;
  }
  .crumb:hover {
    color: var(--text-primary);
    background: var(--pane-tint, rgb(128 128 128 / 0.12));
  }
  .path-field {
    flex: 1;
    min-width: 0;
    height: 22px;
    padding: 0 6px;
    background: var(--bg-code);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    font-family: var(--font-mono);
    font-size: 11.5px;
  }
  .switches {
    flex: none;
    display: flex;
    gap: 12px;
    padding: 2px 10px 6px;
    color: var(--text-tertiary);
    font-size: 11px;
  }
  .switches label {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .conflict,
  .tk-banner {
    margin: 0 6px 6px;
  }
  /* Rows are clicked, never selected as text: a right click on a name selected a word (the
     owner, Mac look 2026-12-13). */
  .list {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 4px 6px;
    outline: none;
    -webkit-user-select: none;
    user-select: none;
  }
  .row {
    display: grid;
    grid-template-columns: 12px 1fr auto auto;
    gap: 8px;
    align-items: center;
    width: 100%;
    height: 24px;
    padding: 0 6px;
    border: none;
    border-radius: 4px;
    background: none;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
  }
  .row:hover {
    background: var(--pane-tint, rgb(128 128 128 / 0.12));
  }
  .row.sel {
    background: color-mix(in srgb, var(--accent) 22%, transparent);
  }
  .kind {
    color: var(--text-tertiary);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .size,
  .date {
    color: var(--text-tertiary);
    font-size: 11px;
    white-space: nowrap;
  }
  .empty {
    margin: 10px;
    color: var(--text-tertiary);
    line-height: 1.45;
  }
  .drop-hint {
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 10px;
    padding: 8px;
    border-radius: 6px;
    background: var(--accent);
    color: var(--on-accent, #fff);
    text-align: center;
    pointer-events: none;
  }
  footer {
    flex: none;
    max-height: 30%;
    overflow: auto;
    border-top: 1px solid var(--border-divider);
    padding: 4px 6px;
  }
  .transfer {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 24px;
  }
  .tname {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  /* theme-kit's progress bar (0.8.5: the fill's sheen while it runs, the empty track breathing,
     none under Reduce Motion; Skein's pulse of 2026-12-15, moved there for both apps, OCU-51). */
  .transfer-bar {
    width: 70px;
  }
  .pct,
  .what {
    color: var(--text-tertiary);
    font-size: 11px;
    white-space: nowrap;
    max-width: 120px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .transfer.failed .what {
    color: var(--danger);
  }
  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent-line);
    font: inherit;
    font-size: 11px;
    text-decoration: underline;
  }
</style>
