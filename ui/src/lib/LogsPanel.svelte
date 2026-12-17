<script lang="ts">
  /**
   * Session logs (DESIGN §10, SKEIN-53; owner, 2026-12-17): the right-hand panel, in the Files and
   * macro list's place, opened from the toolbar's Logs button. A host's sessions by day, the
   * newest first: when, how long, how big, still open or how it ended. A click replays the
   * recording in a tab; Text opens the text log in Kairo (else the default app), Show in Finder
   * shows its files, Delete removes them (never an open session's). It follows the focused tab's
   * host until another is picked.
   */
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';
  import { confirmAction } from './dialog';
  import { humanSize } from './files';
  import { byDay, clock, dayLabel, durationText, endText, ranMs, type HostLogs, type LogSession } from './logs';
  import type { Platform } from './platform';

  let {
    host,
    os,
    onreplay,
    onclose,
  }: {
    /** The focused tab's host folder (its log's), or null. */
    host: string | null;
    os: Platform;
    onreplay: (s: LogSession) => void;
    onclose: () => void;
  } = $props();

  let hosts = $state<HostLogs[]>([]);
  let sessions = $state<LogSession[]>([]);
  /** A host picked in the header; the focused tab's again when the focus moves. */
  let chosen = $state<string | null>(null);
  let note = $state('');
  let now = $state(Date.now());
  let loaded = $state(false);

  const current = $derived(chosen ?? host ?? hosts[0]?.host ?? null);
  const days = $derived(byDay(sessions, now));
  const total = $derived(sessions.reduce((n, s) => n + s.bytes, 0));
  const reveal = $derived(os === 'mac' ? 'Show in Finder' : 'Show in the file manager');
  const closeKeys = $derived(os === 'mac' ? '⌘⇧L' : 'Ctrl+Shift+Alt+L');

  $effect(() => {
    void host;
    chosen = null;
  });

  async function load() {
    try {
      hosts = await invoke<HostLogs[]>('logs_hosts');
      const h = current;
      sessions = h ? await invoke<LogSession[]>('logs_sessions', { host: h }) : [];
      now = Date.now();
    } catch (e) {
      note = String(e);
    } finally {
      loaded = true;
    }
  }
  $effect(() => {
    void current;
    void load();
  });
  // Sessions start and end, and an open one's length grows: read again while the panel shows.
  onMount(() => {
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  });

  function replay(s: LogSession) {
    note = '';
    if (!s.hasCast) {
      note = 'This session has no recording to replay: open its text instead.';
      return;
    }
    onreplay(s);
  }

  async function openText(s: LogSession) {
    note = '';
    try {
      await invoke('logs_open_text', { host: s.host, stem: s.stem });
    } catch (e) {
      note = `Not opened: ${e}`;
    }
  }

  async function show(s: LogSession | null) {
    note = '';
    try {
      await invoke('logs_reveal', s ? { host: s.host, stem: s.stem } : { host: current });
    } catch (e) {
      note = String(e);
    }
  }

  async function remove(s: LogSession) {
    note = '';
    const files = [s.hasText && 'text log', s.hasCast && 'recording', s.hasDebug && 'ssh debug file'].filter(Boolean) as string[];
    const what = files.length > 1 ? `${files.slice(0, -1).join(', ')} and ${files[files.length - 1]}` : (files[0] ?? 'files');
    const when = `${dayLabel(s.started, now)} ${clock(s.started)}`;
    const ok = await confirmAction(
      `Delete the logs of ${s.tab}, ${when}?`,
      `Its ${what}${s.parts > 1 ? ` (${s.parts} parts)` : ''}, ${humanSize(s.bytes)}, are deleted. This cannot be undone.`,
      'Delete',
    );
    if (!ok) return;
    try {
      await invoke('logs_delete', { host: s.host, stem: s.stem });
    } catch (e) {
      note = `Not deleted: ${e}`;
    }
    await load();
  }

  const rowTitle = (s: LogSession) =>
    [endText(s), s.userHost, s.parts > 1 ? `${s.parts} parts` : null, s.hasCast ? 'Click to replay' : 'No recording'].filter(Boolean).join(' · ');
</script>

<aside class="logs" aria-label="Session logs">
  <header>
    <Icon name="logs" size={13} />
    <span class="title">Logs</span>
    {#if hosts.length}
      <select
        class="host"
        value={current ?? ''}
        aria-label="Host"
        onchange={(e) => {
          const v = e.currentTarget.value;
          chosen = v === host ? null : v;
        }}
      >
        {#if current && !hosts.some((h) => h.host === current)}<option value={current}>{current}</option>{/if}
        {#each hosts as h (h.host)}
          <option value={h.host}>{h.host}</option>
        {/each}
      </select>
    {/if}
    <span class="grow"></span>
    <button class="tk-icon-btn tk-small" onclick={() => void show(null)} disabled={!current} aria-label="{reveal}: this host's logs" title="{reveal}: this host's logs"
      ><Icon name="reveal" size={12} /></button
    >
    <button class="tk-icon-btn tk-small" onclick={onclose} aria-label="Close the logs" title="Close ({closeKeys})"><Icon name="close" size={12} /></button>
  </header>

  {#if note}
    <p class="note" role="status">
      {note}
      <button class="tk-icon-btn tk-small" onclick={() => (note = '')} aria-label="Dismiss"><Icon name="close" size={10} /></button>
    </p>
  {/if}

  <div class="list">
    {#if !loaded}
      <!-- First read: nothing to say yet. -->
    {:else if !hosts.length}
      <p class="empty">No session logs yet. Every session is logged, unless its host has “Log every session” off.</p>
    {:else if !sessions.length}
      <p class="empty">No sessions logged for {current}.</p>
    {:else}
      {#each days as d (d.day)}
        <h3 class="group">{d.day}</h3>
        <ul>
          {#each d.sessions as s (s.stem)}
            <li class="session" class:no-cast={!s.hasCast}>
              <button type="button" class="main" onclick={() => replay(s)} title={rowTitle(s)}>
                <span class="dot" class:live={s.open} aria-label={s.open ? 'Still open' : undefined}></span>
                <span class="time">{clock(s.started)}</span>
                {#if s.tab !== s.host}<span class="tab">{s.tab}</span>{/if}
                <span class="grow"></span>
                <span class="dur">{durationText(ranMs(s, now))}</span>
                <span class="size">{humanSize(s.bytes)}</span>
              </button>
              <span class="actions">
                {#if s.hasCast}
                  <button type="button" class="tk-icon-btn tk-small" onclick={() => replay(s)} aria-label="Replay" title="Replay"><Icon name="play" size={12} /></button>
                {/if}
                {#if s.hasText}
                  <button type="button" class="tk-icon-btn tk-small" onclick={() => void openText(s)} aria-label="Open the text" title="Open the text (Kairo, else the default app)"
                    ><Icon name="text" size={12} /></button
                  >
                {/if}
                <button type="button" class="tk-icon-btn tk-small" onclick={() => void show(s)} aria-label={reveal} title={reveal}><Icon name="reveal" size={12} /></button>
                <button
                  type="button"
                  class="tk-icon-btn tk-small"
                  disabled={s.open}
                  onclick={() => void remove(s)}
                  aria-label="Delete"
                  title={s.open ? 'Still open: close its tab first' : 'Delete'}><Icon name="trash" size={12} /></button
                >
              </span>
            </li>
          {/each}
        </ul>
      {/each}
    {/if}
  </div>

  {#if sessions.length}
    <footer>{sessions.length === 1 ? '1 session' : `${sessions.length} sessions`} · {humanSize(total)}</footer>
  {/if}
</aside>

<style>
  /* As the Files panel and the macro list: the sidebar's surface on the right. */
  .logs {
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
  .host {
    min-width: 0;
    max-width: 150px;
    height: 20px;
    padding: 0 4px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font: inherit;
  }
  .grow {
    flex: 1;
  }
  .note {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 6px 8px 0;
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
    margin: 8px 6px 4px;
    color: var(--text-tertiary);
    font-size: 11px;
    font-weight: 600;
  }
  .session {
    position: relative;
    border-radius: 5px;
  }
  .session:hover {
    background: var(--bg-item-hover);
  }
  .main {
    width: 100%;
    height: 24px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 8px;
    border: 0;
    background: none;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .no-cast .main {
    cursor: default;
  }
  .dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }
  .dot.live {
    background: var(--accent);
  }
  .time {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .tab {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
  }
  .dur,
  .size {
    flex: none;
    color: var(--text-tertiary);
    font-variant-numeric: tabular-nums;
  }
  .size {
    min-width: 48px;
    text-align: right;
  }
  /* In the place of the length and size while hovered (the Mac look: a box over them showed
     darker than the row's hover). */
  .actions {
    position: absolute;
    top: 1px;
    right: 4px;
    display: none;
    gap: 2px;
  }
  .session:hover .actions,
  .session:focus-within .actions {
    display: inline-flex;
  }
  .session:hover .dur,
  .session:hover .size,
  .session:focus-within .dur,
  .session:focus-within .size {
    visibility: hidden;
  }
  .empty {
    margin: 10px 10px;
    color: var(--text-tertiary);
  }
  footer {
    flex: none;
    height: var(--bar-height);
    box-sizing: border-box;
    display: flex;
    align-items: center;
    padding: 0 10px;
    border-top: 1px solid var(--border-divider);
    color: var(--text-tertiary);
    font-size: 11px;
  }
</style>
