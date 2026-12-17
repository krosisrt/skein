<script lang="ts">
  /**
   * Debug mode's panel under the terminal (SKEIN-17, DESIGN §11): the debug connection's file,
   * read as it grows (`debug_read`, by path: the last lines still come after the session has
   * closed, and a reconnect's new file follows on), coloured by severity, filtered by level.
   */
  import { untrack } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { Segmented } from '@krosis/theme-kit/svelte';
  import Icon from './Icon.svelte';
  import { debugKind, shown, type DebugFilter, type DebugKind } from './debuglog';

  let { path, level, open = $bindable(true) }: { path: string | null; level: number; open?: boolean } = $props();

  type Line = { n: number; text: string; kind: DebugKind | 'rule' };
  const KEEP = 20_000;
  let lines = $state<Line[]>([]);
  let n = 0;
  let filter = $state<DebugFilter>('all');
  let error = $state('');
  let list: HTMLDivElement | undefined = $state();
  /** Follows the end unless the user scrolled up. */
  let follow = true;

  const visible = $derived(lines.filter((l) => l.kind === 'rule' || shown(l.kind, filter)));
  const problems = $derived(lines.filter((l) => l.kind === 'error').length);

  function add(text: string[], rule?: string) {
    const more: Line[] = [];
    if (rule) more.push({ n: n++, text: rule, kind: 'rule' });
    for (const t of text) more.push({ n: n++, text: t, kind: debugKind(t) });
    if (!more.length) return;
    const all = [...lines, ...more];
    lines = all.length > KEEP ? all.slice(all.length - KEEP) : all;
  }

  // Reads the file every 400 ms; a new path (a reconnect) starts over from its beginning.
  $effect(() => {
    const p = path;
    if (!p) return;
    let from = 0;
    let stopped = false;
    let busy = false;
    untrack(() => {
      if (lines.length) add([], 'Reconnected: a new connection, a new file');
    });
    const tick = async () => {
      if (busy || stopped) return;
      busy = true;
      try {
        const r = await invoke<{ lines: string[]; next: number }>('debug_read', { path: p, from });
        if (stopped) return;
        from = r.next;
        add(r.lines);
        error = '';
      } catch (e) {
        error = String(e);
      } finally {
        busy = false;
      }
    };
    void tick();
    const timer = setInterval(() => void tick(), 400);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  });

  // Stays at the end as lines arrive, unless scrolled up.
  $effect(() => {
    void visible.length;
    if (follow && list) list.scrollTop = list.scrollHeight;
  });

  function onScroll() {
    if (list) follow = list.scrollHeight - list.scrollTop - list.clientHeight < 24;
  }

  const fileName = $derived(path?.split('/').pop() ?? '');
</script>

<section class="debug" class:closed={!open} aria-label="Debug output">
  <header>
    <button class="tk-icon-btn tk-small" onclick={() => (open = !open)} aria-expanded={open} aria-label={open ? 'Fold the debug panel' : 'Unfold the debug panel'}>
      <Icon name={open ? 'down' : 'up'} size={12} />
    </button>
    <span class="title">Debug <code>ssh -{'v'.repeat(level)}</code></span>
    <span class="meta" title={path ?? ''}>a connection of its own · {fileName}</span>
    {#if problems}<span class="count" title="Lines that say something failed">{problems} {problems === 1 ? 'error' : 'errors'}</span>{/if}
    <span class="grow"></span>
    {#if open}
      <span class="filter">
      <Segmented
        label="Debug lines shown"
        bind:value={filter}
        options={[
          { value: 'all', label: 'All' },
          { value: 'debug1', label: 'debug1' },
          { value: 'problems', label: 'Problems' },
        ]}
      />
      </span>
    {/if}
  </header>
  {#if open}
    <div class="lines" bind:this={list} onscroll={onScroll} role="log" aria-live="off">
      {#if error}<div class="line error">{error}</div>{/if}
      {#each visible as l (l.n)}
        {#if l.kind === 'rule'}
          <div class="rule">{l.text}</div>
        {:else}
          <div class="line {l.kind}">{#if l.kind === 'skein'}<span class="tag">skein</span>{l.text.slice(7)}{:else}{l.text}{/if}</div>
        {/if}
      {:else}
        <div class="line empty">{lines.length ? (filter === 'problems' ? 'No errors or warnings.' : 'Nothing at this level.') : 'Waiting for ssh…'}</div>
      {/each}
    </div>
  {/if}
</section>

<style>
  /* Under the terminal and its macro bar: a tint over the pane's own background (theme-kit §4b),
     a divider above, a bar-high head. */
  .debug {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: var(--debug-h);
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border-divider);
    background: var(--pane-tint);
    z-index: 3;
    /* The head drops what does not fit in a narrow pane (the Mac look: it wrapped). */
    container-type: inline-size;
  }
  header {
    flex: none;
    height: var(--bar-height);
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 8px 0 4px;
    font-size: 12px;
    color: var(--text-secondary);
    border-bottom: 1px solid var(--border-divider);
    white-space: nowrap;
    overflow: hidden;
  }
  .closed header {
    border-bottom: none;
  }
  .title {
    flex: none;
    color: var(--text-primary);
  }
  .filter {
    flex: none;
    display: flex;
  }
  @container (max-width: 420px) {
    .meta {
      display: none;
    }
  }
  @container (max-width: 300px) {
    .filter {
      display: none;
    }
  }
  .meta {
    color: var(--text-tertiary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .count {
    color: var(--danger);
    white-space: nowrap;
  }
  .grow {
    flex: 1;
  }
  .lines {
    flex: 1;
    overflow: auto;
    padding: 4px 10px 6px;
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.45;
    user-select: text;
  }
  .line {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--text-primary);
  }
  /* By severity (DESIGN §11): errors red, warnings amber (theme-kit's banner amber), debug1 and
     Skein's own in the text colour, debug2 and debug3 dimmer. */
  .line.error {
    color: var(--danger);
  }
  .line.warning {
    color: #ff9500;
  }
  .line.debug2 {
    color: var(--text-secondary);
  }
  .line.debug3,
  .line.empty {
    color: var(--text-tertiary);
  }
  .tag {
    display: inline-block;
    margin-right: 6px;
    padding: 0 4px;
    border-radius: 3px;
    font-size: 10px;
    color: var(--text-secondary);
    background: var(--pane-tint-strong);
  }
  .rule {
    margin: 6px 0;
    padding-top: 4px;
    border-top: 1px dashed var(--border-divider);
    color: var(--text-tertiary);
    font-family: var(--font-system);
  }
</style>
