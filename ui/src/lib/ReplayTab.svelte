<script lang="ts">
  /**
   * A session's replay (DESIGN §10, SKEIN-53; owner, 2026-12-17): its recording (`.cast`, every
   * part) played in a pane tab of its own, in its host's colours and font, at the size it was
   * recorded (scaled down when the pane is smaller). Play and pause (Space), start again, a
   * timeline to drag (← → move 5 s), the speed, and Skip pauses (on: a pause longer than 2 s
   * plays as 2 s). Output only, as recorded: what was typed shows only as the remote's echo (D7).
   * Placed as a Files tab is, by its pane's rect under the tab row.
   */
  import { invoke } from '@tauri-apps/api/core';
  import { Terminal } from '@xterm/xterm';
  import { Unicode11Addon } from '@xterm/addon-unicode11';
  import { Segmented } from '@krosis/theme-kit/svelte';
  import { useBundledFont } from '@krosis/theme-kit';
  import { onDestroy, onMount, untrack } from 'svelte';
  import Icon from './Icon.svelte';
  import { appearance } from './interface.svelte';
  import { customSchemes } from './customSchemes.svelte';
  import { terminalOptions } from './theme';
  import { dueCount, parseCast, playClock, playTimes, resizeOf, type Recording } from './logs';
  import type { Tab } from './tabs.svelte';

  let {
    tab,
    active,
    shown,
    rect,
    inset = 0,
    framed,
    onfocused,
  }: {
    tab: Tab;
    active: boolean;
    shown: boolean;
    rect: { x: number; y: number; w: number; h: number } | null;
    inset?: number;
    framed: boolean;
    onfocused: () => void;
  } = $props();

  /** A pause longer than this plays as this, while Skip pauses is on. */
  const MAX_IDLE = 2;
  /** Play/pause and ±5 s: the player's, not the terminal's. */
  const PLAYER_KEYS = new Set([' ', 'ArrowLeft', 'ArrowRight']);

  let box: HTMLDivElement;
  let host: HTMLDivElement;
  let term: Terminal | undefined;
  let rec: Recording | null = null;
  let error = $state('');
  let loading = $state(true);

  let times: number[] = [];
  let total = $state(0);
  let pos = $state(0);
  let playing = $state(false);
  let speed = $state('1');
  let skip = $state(true);
  /** Events written to the terminal so far. */
  let applied = 0;
  let scale = $state(1);

  // The terminal's writes are queued: a resize or a reset must wait for the output before it.
  let chain: Promise<void> = Promise.resolve();
  function then(step: () => void | Promise<void>) {
    chain = chain.then(step).catch((e) => console.warn('replay:', e));
  }
  const write = (t: Terminal, s: string) => new Promise<void>((r) => t.write(s, () => r()));

  // ----- The host's look, as its terminal tabs (DESIGN §6) -----
  let terminalSetting: unknown = undefined;
  let fontFamily: string | undefined;
  let fontSize: number | undefined;

  function paint() {
    if (!term) return;
    const o = terminalOptions(terminalSetting, appearance(), fontFamily, fontSize, 100, { custom: customSchemes.byId });
    term.options.theme = o.theme;
    term.options.minimumContrastRatio = o.minimumContrastRatio;
    term.options.drawBoldTextInBrightColors = o.drawBoldTextInBrightColors;
    if (o.fontFamily) term.options.fontFamily = o.fontFamily;
    if (o.fontSize) term.options.fontSize = o.fontSize;
    box.style.background = o.theme?.background ?? '';
    then(fitScale);
  }
  $effect(() => {
    appearance();
    void customSchemes.byId;
    untrack(paint);
  });

  async function readLook(alias: string) {
    try {
      const resolved = await invoke<{ key: string; value: unknown }[]>('host_settings', { alias });
      const get = (k: string) => resolved.find((r) => r.key === k)?.value;
      terminalSetting = get('terminal');
      const size = Number(get('font_size'));
      fontSize = size >= 6 && size <= 48 ? size : undefined;
      const font = get('font');
      const family = typeof font === 'string' && font ? font : undefined;
      await useBundledFont(family);
      fontFamily = family;
    } catch {
      // Skein's own colours, as for a host with no settings.
    }
    paint();
  }

  onMount(() => {
    const t = new Terminal({
      allowProposedApi: true, // unicode11
      disableStdin: true,
      cursorBlink: false,
      fontFamily: "'JetBrains Mono', ui-monospace, Menlo, 'DejaVu Sans Mono', monospace",
      fontSize: 13,
      lineHeight: 1.15,
      scrollback: 10000,
      theme: terminalOptions(undefined, appearance()).theme,
    });
    t.loadAddon(new Unicode11Addon());
    t.unicode.activeVersion = '11';
    // The player's keys are not the terminal's: xterm would take them and stop them there.
    t.attachCustomKeyEventHandler((e) => !PLAYER_KEYS.has(e.key));
    t.open(host);
    term = t;
    const ro = new ResizeObserver(() => fitScale());
    ro.observe(box);
    const r = tab.replay;
    if (r) void start(r.host, r.stem);
    return () => ro.disconnect();
  });

  async function start(hostName: string, stem: string) {
    await readLook(hostName);
    try {
      rec = parseCast(await invoke<string[]>('logs_recording', { host: hostName, stem }));
    } catch (e) {
      error = String(e);
      loading = false;
      return;
    }
    loading = false;
    if (!rec.events.length) {
      error = 'The recording is empty: the session showed nothing.';
      return;
    }
    retime();
    reset();
    play();
  }

  /** The play times for the current Skip pauses, keeping the place reached. */
  function retime() {
    if (!rec) return;
    times = playTimes(rec.events, skip ? MAX_IDLE : null);
    total = times.length ? times[times.length - 1] : 0;
    pos = applied > 0 ? times[applied - 1] : 0;
  }

  function reset() {
    applied = 0;
    const r = rec;
    then(() => {
      if (!term || !r) return;
      term.reset();
      term.resize(r.cols, r.rows);
      fitScale();
    });
  }

  /** Writes the events due by `n` (starting again when it goes back). */
  function apply(n: number) {
    const r = rec;
    if (!r || !term) return;
    if (n < applied) reset();
    let out = '';
    for (let i = applied; i < n; i++) {
      const e = r.events[i];
      if (e.kind === 'o') {
        out += e.data;
        continue;
      }
      const size = resizeOf(e.data);
      if (!size) continue;
      const text = out;
      out = '';
      then(async () => {
        if (!term) return;
        if (text) await write(term, text);
        term.resize(size.cols, size.rows);
        fitScale();
      });
    }
    if (out) {
      const text = out;
      then(() => (term ? write(term, text) : undefined));
    }
    applied = n;
  }

  // ----- Playing -----
  let raf = 0;
  let last = 0;
  function frame(ts: number) {
    if (!playing) return;
    const dt = last ? (ts - last) / 1000 : 0;
    last = ts;
    pos = Math.min(total, pos + dt * Number(speed));
    apply(dueCount(times, pos));
    if (pos >= total) {
      playing = false;
      return;
    }
    raf = requestAnimationFrame(frame);
  }
  function play() {
    if (!rec || playing) return;
    if (pos >= total) {
      pos = 0;
      apply(0);
    }
    playing = true;
    last = 0;
    raf = requestAnimationFrame(frame);
  }
  function pause() {
    playing = false;
    cancelAnimationFrame(raf);
  }
  function seek(to: number) {
    pos = Math.max(0, Math.min(total, to));
    apply(dueCount(times, pos));
  }
  function again() {
    seek(0);
    play();
  }
  onDestroy(() => {
    pause();
    term?.dispose();
  });

  function keys(e: KeyboardEvent) {
    // A control has its own keys (Space presses a button, arrows move the timeline).
    if (e.target instanceof HTMLElement && e.target.closest('.controls')) return;
    if (e.key === ' ') {
      e.preventDefault();
      if (playing) pause();
      else play();
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      seek(pos + (e.key === 'ArrowLeft' ? -5 : 5));
    }
  }

  /** The recorded size in the pane: scaled down to fit, never up. */
  function fitScale() {
    const screen = host?.querySelector<HTMLElement>('.xterm-screen');
    if (!screen || !box) return;
    const w = screen.offsetWidth;
    const h = screen.offsetHeight;
    const room = { w: box.clientWidth - 16, h: box.clientHeight - 16 };
    scale = w && h ? Math.min(1, room.w / w, room.h / h) : 1;
  }

  const speeds = [
    { value: '1', label: '1×' },
    { value: '2', label: '2×' },
    { value: '4', label: '4×' },
    { value: '8', label: '8×' },
  ];
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="replay-tab"
  class:shown
  class:focused={framed && active}
  style:left={rect ? `${rect.x * 100}%` : null}
  style:top={rect ? `calc(${rect.y * 100}% + ${inset}px)` : null}
  style:width={rect ? `${rect.w * 100}%` : null}
  style:height={rect ? `calc(${rect.h * 100}% - ${inset}px)` : null}
  tabindex="-1"
  onpointerdown={onfocused}
  onkeydown={keys}
>
  <div class="stage" bind:this={box}>
    <div class="screen" style:transform={scale < 1 ? `scale(${scale})` : null} bind:this={host}></div>
    {#if loading}
      <p class="say">Reading the recording…</p>
    {:else if error}
      <p class="say error">{error}</p>
    {/if}
  </div>
  <div class="controls" aria-label="Replay">
    {#if playing}
      <button class="tk-icon-btn tk-small" onclick={pause} disabled={!total} aria-label="Pause" title="Pause (Space)"><Icon name="pause" size={14} /></button>
    {:else}
      <button class="tk-icon-btn tk-small" onclick={play} disabled={!total} aria-label="Play" title="Play (Space)"><Icon name="play" size={14} /></button>
    {/if}
    <button class="tk-icon-btn tk-small" onclick={again} disabled={!total} aria-label="Start again" title="Start again"><Icon name="restart" size={14} /></button>
    <span class="clock">{playClock(pos)} / {playClock(total)}</span>
    <input
      class="timeline"
      type="range"
      min="0"
      max={total || 1}
      step="0.1"
      value={pos}
      disabled={!total}
      aria-label="Timeline"
      oninput={(e) => seek(Number(e.currentTarget.value))}
    />
    <span class="speed"><Segmented options={speeds} bind:value={speed} label="Speed" /></span>
    <label class="skip" title="A pause longer than {MAX_IDLE} s plays as {MAX_IDLE} s">
      <input
        type="checkbox"
        bind:checked={skip}
        onchange={() => {
          retime();
          seek(pos);
        }}
      />
      Skip pauses
    </label>
  </div>
</div>

<style>
  /* As a terminal's pane: laid out always, visible only when its tab is shown. */
  .replay-tab {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    visibility: hidden;
    background: var(--bg-sidebar);
  }
  .replay-tab.shown {
    visibility: visible;
    z-index: 1;
  }
  /* It takes the keys when clicked (tabindex): no focus ring round the whole pane. */
  .replay-tab:focus {
    outline: none;
  }
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    padding: 8px;
  }
  .screen {
    transform-origin: top left;
    width: max-content;
  }
  .say {
    position: absolute;
    left: 16px;
    top: 12px;
    margin: 0;
    padding: 4px 8px;
    background: var(--bg-raised);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    color: var(--text-secondary);
    font-size: 12px;
  }
  .say.error {
    color: var(--group-staging);
  }
  /* A bar (STYLE.md, Bars): --bar-height, 22 px controls. */
  .controls {
    flex: none;
    box-sizing: border-box;
    height: var(--bar-height);
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 8px;
    background: var(--pane-tint, var(--bg-sidebar));
    border-top: 1px solid var(--border-divider);
    color: var(--text-secondary);
    font-size: 12px;
  }
  .clock {
    flex: none;
    font-variant-numeric: tabular-nums;
    min-width: 92px;
  }
  .timeline {
    flex: 1;
    min-width: 60px;
    accent-color: var(--accent);
  }
  .speed {
    display: inline-flex;
    zoom: 0.85;
  }
  .skip {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }
</style>
